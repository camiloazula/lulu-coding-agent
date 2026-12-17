//! The failure ladder's cases: one fixture a rung, and what each must show.

use super::*;

/// What a case must show.
pub(super) enum Expect {
    /// The plugin is refused whole, and the reason holds the text.
    Rejected(&'static str),
    /// The plugin loads with one finding on this rung, about this component.
    Finding(Rung, Component, &'static str),
    /// The plugin loads and nothing is reported.
    Clean,
}

pub(super) struct Case {
    pub(super) label: &'static str,
    pub(super) mutate: fn(&Path),
    pub(super) expect: Expect,
    pub(super) keeps: Keeps,
}

#[cfg(unix)]
fn outside_folder() -> &'static Path {
    static OUTSIDE: std::sync::OnceLock<TempDir> = std::sync::OnceLock::new();
    OUTSIDE
        .get_or_init(|| {
            let outside = TempDir::new().unwrap();
            std::fs::create_dir_all(outside.path().join("elsewhere")).unwrap();
            std::fs::write(outside.path().join("elsewhere.json"), mcp_text()).unwrap();
            outside
        })
        .path()
}

pub(super) fn cases() -> Vec<Case> {
    let none = Keeps {
        skills: false,
        mcp: false,
        gate: false,
        log: false,
    };
    let mut cases = rejected_cases(none);
    cases.extend(reported_cases());
    cases.extend(invalid_skills_and_servers_cases());
    cases.extend(invalid_hooks_cases());
    // A fixed location that is a link invalidates its type, wherever it
    // points.
    #[cfg(unix)]
    cases.extend(outside_link_cases(none));
    // A link that stays inside the plugin is refused too: lulu follows no
    // link in a plugin (stricter than §4.1, and said on the spec page).
    #[cfg(unix)]
    cases.extend(inside_link_cases());
    cases.extend(gate_closed_cases());
    cases.extend(skipped_cases());
    cases.extend(clean_cases());
    cases
}

/// The plugin is refused whole.
fn rejected_cases(none: Keeps) -> Vec<Case> {
    vec![
        Case {
            label: "no manifest",
            mutate: |dir| std::fs::remove_file(dir.join("plugin.json")).unwrap(),
            expect: Expect::Rejected("no plugin.json"),
            keeps: none,
        },
        Case {
            label: "unparseable manifest",
            mutate: |dir| write(dir, "plugin.json", "{ not json"),
            expect: Expect::Rejected("not valid JSON"),
            keeps: none,
        },
        Case {
            label: "unrecognised $schema",
            mutate: |dir| {
                replace_manifest(
                    dir,
                    &json!({"$schema": "https://agent-plugins.org/schemas/2.0.0/plugin.schema.json", "name": "subject"}),
                );
            },
            expect: Expect::Rejected("$schema"),
            keeps: none,
        },
        Case {
            label: "missing $schema",
            mutate: |dir| replace_manifest(dir, &json!({"name": "subject"})),
            expect: Expect::Rejected("no $schema"),
            keeps: none,
        },
        Case {
            label: "invalid name",
            mutate: |dir| replace_manifest(dir, &json!({"$schema": SCHEMA_ID, "name": "Subject"})),
            expect: Expect::Rejected("name rule"),
            keeps: none,
        },
        Case {
            label: "name that is not the folder",
            mutate: |dir| replace_manifest(dir, &json!({"$schema": SCHEMA_ID, "name": "other"})),
            expect: Expect::Rejected("is not the folder name"),
            keeps: none,
        },
        Case {
            label: "another schema violation",
            mutate: |dir| {
                replace_manifest(
                    dir,
                    &json!({"$schema": SCHEMA_ID, "name": "subject", "version": 2}),
                );
            },
            expect: Expect::Rejected("version must be a string"),
            keeps: none,
        },
        Case {
            label: "hooks declared in both places",
            mutate: |dir| {
                replace_manifest(
                    dir,
                    &json!({"$schema": SCHEMA_ID, "name": "subject", "extensions": {
                        "dev.lulu": {"hooks": {"protocol": 1, "hooks": {}}}}}),
                );
            },
            expect: Expect::Rejected("both"),
            keeps: none,
        },
    ]
}

/// Reported and ignored: the plugin loads whole.
fn reported_cases() -> Vec<Case> {
    vec![
        Case {
            label: "unknown top-level field",
            mutate: |dir| {
                replace_manifest(
                    dir,
                    &json!({"$schema": SCHEMA_ID, "name": "subject", "color": "red"}),
                );
            },
            expect: Expect::Finding(Rung::Reported, Component::Manifest, "color"),
            keeps: ALL,
        },
        Case {
            label: "extensions that is not an object",
            mutate: |dir| {
                replace_manifest(
                    dir,
                    &json!({"$schema": SCHEMA_ID, "name": "subject", "extensions": 4}),
                );
            },
            expect: Expect::Finding(Rung::Reported, Component::Manifest, "extensions"),
            keeps: ALL,
        },
        Case {
            label: "extensions that is not an object of objects",
            mutate: |dir| {
                replace_manifest(
                    dir,
                    &json!({"$schema": SCHEMA_ID, "name": "subject", "extensions": {"com.a": "x"}}),
                );
            },
            expect: Expect::Finding(Rung::Reported, Component::Manifest, "extensions"),
            keeps: ALL,
        },
        Case {
            label: "a foreign namespace entry",
            mutate: |dir| {
                replace_manifest(
                    dir,
                    &json!({"$schema": SCHEMA_ID, "name": "subject", "extensions": {"com.other": {"a": 1}}}),
                );
            },
            expect: Expect::Finding(Rung::Reported, Component::Namespace, "com.other"),
            keeps: ALL,
        },
        Case {
            label: "a foreign namespace folder",
            mutate: |dir| write(dir, "org.other/file", "x"),
            expect: Expect::Finding(Rung::Reported, Component::Namespace, "org.other"),
            keeps: ALL,
        },
    ]
}

/// One component type invalid, the skills or the servers: their siblings
/// load.
fn invalid_skills_and_servers_cases() -> Vec<Case> {
    vec![
        Case {
            label: "skills is a file",
            mutate: |dir| {
                std::fs::remove_dir_all(dir.join("skills")).unwrap();
                write(dir, "skills", "not a folder");
            },
            expect: Expect::Finding(Rung::TypeInvalid, Component::Skills, "not a folder"),
            keeps: Keeps {
                skills: false,
                ..ALL
            },
        },
        Case {
            label: "mcp.json is a folder",
            mutate: |dir| {
                std::fs::remove_file(dir.join("mcp.json")).unwrap();
                std::fs::create_dir(dir.join("mcp.json")).unwrap();
            },
            expect: Expect::Finding(Rung::TypeInvalid, Component::Mcp, "not a file"),
            keeps: Keeps { mcp: false, ..ALL },
        },
        Case {
            label: "mcp.json of another spec version",
            mutate: |dir| {
                write(
                    dir,
                    "mcp.json",
                    r#"{"$schema":"https://agent-plugins.org/schemas/2.0.0/mcp.schema.json","mcpServers":{}}"#,
                );
            },
            expect: Expect::Finding(Rung::TypeInvalid, Component::Mcp, "MCP is off"),
            keeps: Keeps { mcp: false, ..ALL },
        },
        Case {
            label: "mcp.json that is not JSON",
            mutate: |dir| write(dir, "mcp.json", "["),
            expect: Expect::Finding(Rung::TypeInvalid, Component::Mcp, "not valid JSON"),
            keeps: Keeps { mcp: false, ..ALL },
        },
        Case {
            label: "mcp.json with a field the schema does not allow",
            mutate: |dir| {
                write(
                    dir,
                    "mcp.json",
                    &json!({"$schema": MCP_SCHEMA_ID, "mcpServers": {}, "servers": {}}).to_string(),
                );
            },
            expect: Expect::Finding(
                Rung::TypeInvalid,
                Component::Mcp,
                "does not allow (servers)",
            ),
            keeps: Keeps { mcp: false, ..ALL },
        },
    ]
}

/// One component type invalid, of the hooks: their siblings load.
fn invalid_hooks_cases() -> Vec<Case> {
    vec![
        Case {
            label: "extensions ignored whole while it holds dev.lulu",
            mutate: |dir| {
                replace_manifest(
                    dir,
                    &json!({"$schema": SCHEMA_ID, "name": "subject", "extensions": {
                        "dev.lulu": {}, "com.a": "not an object"}}),
                );
            },
            expect: Expect::Finding(Rung::TypeInvalid, Component::Hooks, "cannot be read"),
            keeps: Keeps {
                gate: false,
                log: false,
                ..ALL
            },
        },
        Case {
            label: "hooks.json that does not parse",
            mutate: |dir| write(dir, "dev.lulu/hooks.json", "{ nope"),
            expect: Expect::Finding(Rung::TypeInvalid, Component::Hooks, "not valid JSON"),
            keeps: Keeps {
                gate: false,
                log: false,
                ..ALL
            },
        },
        Case {
            label: "hooks.json of another protocol",
            mutate: |dir| write(dir, "dev.lulu/hooks.json", r#"{"protocol":2,"hooks":{}}"#),
            expect: Expect::Finding(Rung::TypeInvalid, Component::Hooks, "protocol 2"),
            keeps: Keeps {
                gate: false,
                log: false,
                ..ALL
            },
        },
        Case {
            label: "hooks.json naming an unknown hook point",
            mutate: |dir| {
                write(
                    dir,
                    "dev.lulu/hooks.json",
                    r#"{"protocol":1,"hooks":{"before_tool_interactive":{"command":["x"]},"after_turn":{"command":["y"]}}}"#,
                );
            },
            expect: Expect::Finding(
                Rung::TypeInvalid,
                Component::Hooks,
                "before_tool_interactive",
            ),
            keeps: Keeps {
                gate: false,
                log: false,
                ..ALL
            },
        },
        Case {
            label: "dev.lulu is a file",
            mutate: |dir| {
                std::fs::remove_dir_all(dir.join("dev.lulu")).unwrap();
                write(dir, "dev.lulu", "x");
            },
            expect: Expect::Finding(Rung::TypeInvalid, Component::Hooks, "not a folder"),
            keeps: Keeps {
                gate: false,
                log: false,
                ..ALL
            },
        },
    ]
}

/// A fixed location that is a link resolving outside the plugin.
#[cfg(unix)]
fn outside_link_cases(none: Keeps) -> Vec<Case> {
    let mut cases = Vec::new();
    cases.push(Case {
        label: "skills resolving outside the plugin",
        mutate: |dir| {
            std::fs::remove_dir_all(dir.join("skills")).unwrap();
            symlink(&outside_folder().join("elsewhere"), &dir.join("skills"));
        },
        expect: Expect::Finding(Rung::TypeInvalid, Component::Skills, "symbolic link"),
        keeps: Keeps {
            skills: false,
            ..ALL
        },
    });
    cases.push(Case {
        label: "mcp.json resolving outside the plugin",
        mutate: |dir| {
            std::fs::remove_file(dir.join("mcp.json")).unwrap();
            symlink(
                &outside_folder().join("elsewhere.json"),
                &dir.join("mcp.json"),
            );
        },
        expect: Expect::Finding(Rung::TypeInvalid, Component::Mcp, "symbolic link"),
        keeps: Keeps { mcp: false, ..ALL },
    });
    cases.push(Case {
        label: "hooks.json resolving outside the plugin",
        mutate: |dir| {
            std::fs::remove_file(dir.join("dev.lulu/hooks.json")).unwrap();
            symlink(
                &outside_folder().join("elsewhere.json"),
                &dir.join("dev.lulu/hooks.json"),
            );
        },
        expect: Expect::Finding(Rung::TypeInvalid, Component::Hooks, "symbolic link"),
        keeps: Keeps {
            gate: false,
            log: false,
            ..ALL
        },
    });
    cases.push(Case {
        label: "manifest resolving outside the plugin",
        mutate: |dir| {
            std::fs::remove_file(dir.join("plugin.json")).unwrap();
            let outside = outside_folder().join("manifest-subject.json");
            std::fs::write(&outside, manifest_text("subject")).unwrap();
            symlink(&outside, &dir.join("plugin.json"));
        },
        expect: Expect::Rejected("plugin.json"),
        keeps: none,
    });
    cases
}

/// A fixed location that is a link inside the plugin.
#[cfg(unix)]
fn inside_link_cases() -> Vec<Case> {
    vec![
        Case {
            label: "skills linked to a folder inside the plugin",
            mutate: |dir| {
                std::fs::rename(dir.join("skills"), dir.join("real-skills")).unwrap();
                symlink(&dir.join("real-skills"), &dir.join("skills"));
            },
            expect: Expect::Finding(Rung::TypeInvalid, Component::Skills, "symbolic link"),
            keeps: Keeps {
                skills: false,
                ..ALL
            },
        },
        Case {
            label: "mcp.json linked to a file inside the plugin",
            mutate: |dir| {
                std::fs::rename(dir.join("mcp.json"), dir.join("real-mcp.json")).unwrap();
                symlink(&dir.join("real-mcp.json"), &dir.join("mcp.json"));
            },
            expect: Expect::Finding(Rung::TypeInvalid, Component::Mcp, "symbolic link"),
            keeps: Keeps { mcp: false, ..ALL },
        },
        Case {
            label: "hooks.json linked to a file inside the plugin",
            mutate: |dir| {
                std::fs::rename(
                    dir.join("dev.lulu/hooks.json"),
                    dir.join("dev.lulu/real-hooks.json"),
                )
                .unwrap();
                symlink(
                    &dir.join("dev.lulu/real-hooks.json"),
                    &dir.join("dev.lulu/hooks.json"),
                );
            },
            expect: Expect::Finding(Rung::TypeInvalid, Component::Hooks, "symbolic link"),
            keeps: Keeps {
                gate: false,
                log: false,
                ..ALL
            },
        },
        Case {
            label: "dev.lulu linked to a folder inside the plugin",
            mutate: |dir| {
                std::fs::rename(dir.join("dev.lulu"), dir.join("real-dev")).unwrap();
                symlink(&dir.join("real-dev"), &dir.join("dev.lulu"));
            },
            expect: Expect::Finding(Rung::TypeInvalid, Component::Hooks, "symbolic link"),
            keeps: Keeps {
                gate: false,
                log: false,
                ..ALL
            },
        },
    ]
}

/// One gate fails closed: the other hooks load.
fn gate_closed_cases() -> Vec<Case> {
    vec![
        Case {
            label: "a gate in mode server, which does not run",
            mutate: |dir| {
                write_hooks(
                    dir,
                    r#"{"command":["./dev.lulu/gate"],"mode":"server"}"#,
                    LOG,
                );
            },
            expect: Expect::Finding(
                Rung::GateClosed,
                Component::Hooks,
                "before_tool: mode server",
            ),
            // Listed, never run.
            keeps: ALL,
        },
        Case {
            label: "a gate with a bad matcher",
            mutate: |dir| {
                write_hooks(
                    dir,
                    r#"{"command":["./dev.lulu/gate"],"matcher":"(write"}"#,
                    LOG,
                );
            },
            expect: Expect::Finding(Rung::GateClosed, Component::Hooks, "before_tool: matcher"),
            keeps: Keeps { gate: false, ..ALL },
        },
        Case {
            label: "async on a gate",
            mutate: |dir| write_hooks(dir, r#"{"command":["./dev.lulu/gate"],"async":true}"#, LOG),
            expect: Expect::Finding(Rung::GateClosed, Component::Hooks, "async is not allowed"),
            keeps: Keeps { gate: false, ..ALL },
        },
        Case {
            label: "a gate whose command is a shell string",
            mutate: |dir| write_hooks(dir, r#"{"command":"./dev.lulu/gate --strict"}"#, LOG),
            expect: Expect::Finding(Rung::GateClosed, Component::Hooks, "shell string"),
            keeps: Keeps { gate: false, ..ALL },
        },
        Case {
            label: "a gate whose command holds a space",
            mutate: |dir| write_hooks(dir, r#"{"command":["./dev.lulu/gate --strict"]}"#, LOG),
            expect: Expect::Finding(Rung::GateClosed, Component::Hooks, "shell string"),
            keeps: Keeps { gate: false, ..ALL },
        },
        Case {
            label: "a gate with an unknown field",
            mutate: |dir| {
                write_hooks(
                    dir,
                    r#"{"command":["./dev.lulu/gate"],"tools":"bash"}"#,
                    LOG,
                );
            },
            expect: Expect::Finding(Rung::GateClosed, Component::Hooks, "unknown field"),
            keeps: Keeps { gate: false, ..ALL },
        },
        Case {
            label: "a gate whose command climbs out of the folder by name",
            mutate: |dir| write_hooks(dir, r#"{"command":["../gate"]}"#, LOG),
            expect: Expect::Finding(Rung::GateClosed, Component::Hooks, "neither a bare name"),
            keeps: Keeps { gate: false, ..ALL },
        },
    ]
}

/// One item skipped: the rest of its component loads.
fn skipped_cases() -> Vec<Case> {
    vec![
        Case {
            label: "an observer in mode server, which does not run",
            mutate: |dir| {
                write_hooks(
                    dir,
                    GATE,
                    r#"{"command":["./dev.lulu/log"],"mode":"server"}"#,
                );
            },
            expect: Expect::Finding(Rung::Skipped, Component::Hooks, "after_turn: mode server"),
            keeps: ALL,
        },
        Case {
            label: "async where the hook does not take it",
            mutate: |dir| {
                write(
                    dir,
                    "dev.lulu/hooks.json",
                    &format!(
                        r#"{{"protocol":1,"hooks":{{"before_tool":{GATE},"after_turn":{LOG},"before_finish":{{"command":["./dev.lulu/f"],"async":true}}}}}}"#
                    ),
                );
            },
            expect: Expect::Finding(Rung::Skipped, Component::Hooks, "before_finish: async"),
            keeps: ALL,
        },
        Case {
            label: "a matcher on before_finish",
            mutate: |dir| {
                write(
                    dir,
                    "dev.lulu/hooks.json",
                    &format!(
                        r#"{{"protocol":1,"hooks":{{"before_tool":{GATE},"after_turn":{LOG},"before_finish":{{"command":["./dev.lulu/f"],"matcher":"x"}}}}}}"#
                    ),
                );
            },
            expect: Expect::Finding(Rung::Skipped, Component::Hooks, "matcher is for tool hooks"),
            keeps: ALL,
        },
        Case {
            label: "a bad command on an observer",
            mutate: |dir| write_hooks(dir, GATE, r#"{"command":[]}"#),
            expect: Expect::Finding(
                Rung::Skipped,
                Component::Hooks,
                "after_turn: command is empty",
            ),
            keeps: Keeps { log: false, ..ALL },
        },
        Case {
            label: "an unknown field on after_tool",
            mutate: |dir| {
                write(
                    dir,
                    "dev.lulu/hooks.json",
                    &format!(
                        r#"{{"protocol":1,"hooks":{{"before_tool":{GATE},"after_turn":{LOG},"after_tool":{{"command":["./dev.lulu/t"],"retries":3}}}}}}"#
                    ),
                );
            },
            expect: Expect::Finding(Rung::Skipped, Component::Hooks, "after_tool: unknown field"),
            keeps: ALL,
        },
        Case {
            label: "a status message that is too long",
            mutate: |dir| {
                write_hooks(
                    dir,
                    GATE,
                    &format!(
                        r#"{{"command":["./dev.lulu/log"],"status_message":"{}"}}"#,
                        "x".repeat(61)
                    ),
                );
            },
            expect: Expect::Finding(Rung::Skipped, Component::Hooks, "status_message"),
            keeps: Keeps { log: false, ..ALL },
        },
    ]
}

/// Not an error: nothing is reported.
fn clean_cases() -> Vec<Case> {
    vec![
        Case {
            label: "no skills folder",
            mutate: |dir| std::fs::remove_dir_all(dir.join("skills")).unwrap(),
            expect: Expect::Clean,
            keeps: Keeps {
                skills: false,
                ..ALL
            },
        },
        Case {
            label: "no mcp.json",
            mutate: |dir| std::fs::remove_file(dir.join("mcp.json")).unwrap(),
            expect: Expect::Clean,
            keeps: Keeps { mcp: false, ..ALL },
        },
        Case {
            label: "no dev.lulu folder",
            mutate: |dir| std::fs::remove_dir_all(dir.join("dev.lulu")).unwrap(),
            expect: Expect::Clean,
            keeps: Keeps {
                gate: false,
                log: false,
                ..ALL
            },
        },
        Case {
            label: "a command that does not exist on disk",
            mutate: |dir| write_hooks(dir, r#"{"command":["./dev.lulu/not-there"]}"#, LOG),
            expect: Expect::Clean,
            keeps: ALL,
        },
    ]
}
