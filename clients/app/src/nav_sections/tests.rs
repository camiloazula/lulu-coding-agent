//! The Settings sections' tests: the groups, their order, and the commands that open a section.

use super::*;

#[test]
fn four_groups_hold_fifteen_sections_in_the_designs_order() {
    let names: Vec<(&str, Vec<&str>)> = NavGroup::ALL
        .into_iter()
        .map(|group| {
            (
                group.name(),
                group.sections().map(NavSection::name).collect(),
            )
        })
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
    let opened = |builtin| NavSection::opened_by(builtin);
    assert_eq!(opened(Builtin::Provider), Some(NavSection::Providers));
    assert_eq!(
        opened(Builtin::Capabilities),
        Some(NavSection::Capabilities)
    );
    assert_eq!(opened(Builtin::Sandbox), Some(NavSection::Security));
    assert_eq!(opened(Builtin::Security), Some(NavSection::Security));
    assert_eq!(opened(Builtin::Skills), Some(NavSection::Skills));
    assert_eq!(opened(Builtin::Plugins), Some(NavSection::Plugins));
    assert_eq!(opened(Builtin::Mcp), Some(NavSection::Mcp));
    assert_eq!(opened(Builtin::Websearch), Some(NavSection::WebSearch));
    assert_eq!(opened(Builtin::Logger), Some(NavSection::Logs));
    assert_eq!(opened(Builtin::Telemetry), Some(NavSection::Logs));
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
    for section in NavSection::ALL {
        assert_eq!(NavSection::named(section.name()), Some(section));
    }
    assert_eq!(NavSection::named("Nothing"), None);
}
