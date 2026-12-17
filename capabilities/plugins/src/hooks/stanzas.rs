//! The stanzas a hooks declaration holds beside its hooks: `egress_proxy`,
//! `secrets`, `tools` and `outside_sandbox`.

use serde_json::Value;

use super::{
    EgressStanza, EgressStanzaError, OutsideSandbox, OutsideSandboxError, PluginHooks, RefusedTool,
    SecretsStanzaError, DEFAULT_EGRESS_ARG, MAX_OUTSIDE_SANDBOX_WHY,
};

/// Parse `egress_proxy`: `{ "server": "<name>" }` with an optional `arg`
/// (default [`DEFAULT_EGRESS_ARG`]; `{proxy}` stands for `127.0.0.1:<port>`),
/// or `{ "server": "<name>", "env": "HTTPS_PROXY" }`; never both.
pub(super) fn parse_egress(value: &Value) -> Result<EgressStanza, EgressStanzaError> {
    use capabilities_core::EgressHow;
    let Value::Object(map) = value else {
        return Err(EgressStanzaError::NotObject);
    };
    if let Some(unknown) = map
        .keys()
        .find(|key| !matches!(key.as_str(), "server" | "arg" | "env"))
    {
        return Err(EgressStanzaError::UnknownField {
            field: unknown.clone(),
        });
    }
    let server = match map.get("server") {
        Some(Value::String(name)) if !name.is_empty() && !name.chars().any(char::is_control) => {
            name.clone()
        }
        Some(_) => return Err(EgressStanzaError::ServerName),
        None => return Err(EgressStanzaError::NoServer),
    };
    let how = match (map.get("arg"), map.get("env")) {
        (Some(_), Some(_)) => return Err(EgressStanzaError::ArgAndEnv),
        (None, None) => EgressHow::Arg(DEFAULT_EGRESS_ARG.to_owned()),
        (Some(Value::String(arg)), None) => {
            if !arg.contains("{proxy}") {
                return Err(EgressStanzaError::ArgNoProxy);
            }
            if arg.chars().any(char::is_control) {
                return Err(EgressStanzaError::ArgLines);
            }
            EgressHow::Arg(arg.clone())
        }
        (None, Some(Value::String(name))) => {
            if !config::schema::is_variable_name(name) {
                return Err(EgressStanzaError::EnvName);
            }
            if name == "PLUGIN_ROOT" || name == "PLUGIN_DATA" {
                return Err(EgressStanzaError::EnvReserved { name: name.clone() });
            }
            // The server's launcher reads its environment before the
            // sandbox applies (`crate::mcp::unsafe_variable`).
            if crate::mcp::unsafe_variable(name) {
                return Err(EgressStanzaError::EnvUnsafe { name: name.clone() });
            }
            EgressHow::Env(name.clone())
        }
        (Some(_), None) => return Err(EgressStanzaError::ArgNotString),
        (None, Some(_)) => return Err(EgressStanzaError::EnvNotString),
    };
    Ok(EgressStanza { server, how })
}

/// Parse `secrets`: a list of `{ "server", "env", "label", "url"?,
/// "optional"? }`, each by the rules of [`capabilities_core::SecretFromStore`],
/// and no variable named twice for one server. Whether each `server` is one of
/// the plugin's is for discovery, which reads `mcp.json`.
pub(super) fn parse_secrets(
    value: &Value,
) -> Result<Vec<capabilities_core::SecretDeclaration>, SecretsStanzaError> {
    let declared: Vec<capabilities_core::SecretDeclaration> =
        serde_json::from_value(value.clone()).map_err(SecretsStanzaError::Decode)?;
    let mut seen = std::collections::HashSet::new();
    for entry in &declared {
        if entry.server.is_empty() || entry.server.chars().any(char::is_control) {
            return Err(SecretsStanzaError::ServerName);
        }
        entry
            .secret()
            .check()
            .map_err(|why| SecretsStanzaError::Spec {
                env: entry.env.clone(),
                server: entry.server.clone(),
                why,
            })?;
        // Set in the server's launcher before the sandbox applies, as an
        // `mcp.json` `env` is (`crate::mcp::unsafe_variable`).
        if crate::mcp::unsafe_variable(&entry.env) {
            return Err(SecretsStanzaError::Unsafe {
                env: entry.env.clone(),
                server: entry.server.clone(),
            });
        }
        if !seen.insert((entry.server.as_str(), entry.env.as_str())) {
            return Err(SecretsStanzaError::Twice {
                env: entry.env.clone(),
                server: entry.server.clone(),
            });
        }
    }
    Ok(declared)
}

/// Parse `tools`: an object from canonical name to `{ "server", "tool",
/// "args" }`, each entry checked by [`capabilities_core::ToolAlias::check`].
/// An entry that fails is refused alone, and a stanza that is not an object
/// refuses every alias, never the declaration.
pub(super) fn parse_tools(value: &Value, hooks: &mut PluginHooks) {
    let Value::Object(entries) = value else {
        hooks.refused_tools.push(RefusedTool {
            name: "tools".to_owned(),
            reason: "it is not an object of canonical tool names".to_owned(),
        });
        return;
    };
    for (name, entry) in entries {
        match capabilities_core::ToolAlias::check(name, entry) {
            Ok(alias) => hooks.tools.push(alias),
            // A name lulu does not know is from the file alone: the row
            // shows it only quoted and cut, in the reason.
            Err(reason) => hooks.refused_tools.push(RefusedTool {
                name: capabilities_core::CanonicalTool::parse(name)
                    .map_or("tools", capabilities_core::CanonicalTool::as_str)
                    .to_owned(),
                // A parser's words can quote the file (an unknown field).
                reason: capabilities_core::sanitize_text(&reason.to_string()).into_owned(),
            }),
        }
    }
}

/// Parse `outside_sandbox`: a list of `{ "server", "why" }`, each server once,
/// `why` one line of at most [`MAX_OUTSIDE_SANDBOX_WHY`] characters. Whether
/// each `server` is one of the plugin's stdio servers is for discovery.
pub(super) fn parse_outside_sandbox(
    value: &Value,
) -> Result<Vec<OutsideSandbox>, OutsideSandboxError> {
    let Value::Array(entries) = value else {
        return Err(OutsideSandboxError::NotList);
    };
    let mut out: Vec<OutsideSandbox> = Vec::with_capacity(entries.len());
    for entry in entries {
        let Value::Object(map) = entry else {
            return Err(OutsideSandboxError::EntryNotObject);
        };
        if let Some(unknown) = map
            .keys()
            .find(|key| !matches!(key.as_str(), "server" | "why"))
        {
            return Err(OutsideSandboxError::UnknownField {
                field: unknown.clone(),
            });
        }
        let server = match map.get("server") {
            Some(Value::String(name))
                if !name.is_empty() && !name.chars().any(char::is_control) =>
            {
                name.clone()
            }
            Some(_) => return Err(OutsideSandboxError::ServerName),
            None => return Err(OutsideSandboxError::NoServer),
        };
        let why = match map.get("why") {
            Some(Value::String(why)) if !why.trim().is_empty() => why.trim().to_owned(),
            Some(Value::String(_)) | None => {
                return Err(OutsideSandboxError::NoWhy { server });
            }
            Some(_) => return Err(OutsideSandboxError::WhyNotString),
        };
        if why.chars().any(char::is_control) {
            return Err(OutsideSandboxError::WhyLines);
        }
        if why.chars().count() > MAX_OUTSIDE_SANDBOX_WHY {
            return Err(OutsideSandboxError::WhyTooLong);
        }
        if out.iter().any(|seen| seen.server == server) {
            return Err(OutsideSandboxError::Twice { server });
        }
        out.push(OutsideSandbox { server, why });
    }
    Ok(out)
}

#[cfg(test)]
mod secrets_tests {
    use super::*;
    use crate::hooks::{parse_hooks, HooksError};
    use serde_json::json;

    fn secrets(value: &Value) -> Result<Vec<capabilities_core::SecretDeclaration>, HooksError> {
        parse_hooks(&json!({"protocol": 1, "secrets": value})).map(|hooks| hooks.secrets)
    }

    #[test]
    fn the_stanza_reads_in_order_with_optional_defaulting_to_false() {
        let read = secrets(&json!([
            {"server": "tavily", "env": "TAVILY_API_KEY", "label": "Tavily API key", "url": "https://app.tavily.com"},
            {"server": "tavily", "env": "TAVILY_OTHER", "label": "Other", "optional": true}
        ]))
        .unwrap();
        assert_eq!(read.len(), 2);
        assert_eq!(read[0].env, "TAVILY_API_KEY");
        assert_eq!(read[0].url.as_deref(), Some("https://app.tavily.com"));
        assert!(!read[0].optional);
        assert!(read[1].optional);
        assert!(secrets(&json!([])).unwrap().is_empty());
    }

    /// A stanza lulu cannot read invalidates the whole declaration, with the
    /// reason, as a bad `egress_proxy` does.
    #[test]
    fn a_stanza_that_cannot_be_read_invalidates_the_declaration() {
        let entry = |extra: Value| {
            let mut base = json!({"server": "s", "env": "KEY", "label": "Key"});
            for (key, value) in extra.as_object().unwrap() {
                base[key] = value.clone();
            }
            json!([base])
        };
        for (bad, says) in [
            (json!({"server": "s"}), "invalid type"),
            (
                json!([{"server": "s", "env": "KEY"}]),
                "missing field `label`",
            ),
            (entry(json!({"env": "not a name"})), "capital letters"),
            (entry(json!({"env": "PLUGIN_DATA"})), "lulu sets it"),
            (entry(json!({"env": "PLUGIN_ROOT"})), "lulu sets it"),
            (entry(json!({"label": "x".repeat(61)})), "60 characters"),
            (entry(json!({"url": "http://app.tavily.com"})), "https"),
            (entry(json!({"server": ""})), "server must be"),
            (entry(json!({"value": "sk-1"})), "unknown field"),
            (entry(json!({"optional": "yes"})), "invalid type"),
            (
                json!([
                    {"server": "s", "env": "KEY", "label": "Key"},
                    {"server": "s", "env": "KEY", "label": "Again"}
                ]),
                "declared twice",
            ),
        ] {
            match secrets(&bad) {
                Err(HooksError::Secrets(why)) => {
                    assert!(why.to_string().contains(says), "{bad}: {why}");
                }
                other => panic!("{bad}: {other:?}"),
            }
        }
    }
}

#[cfg(test)]
mod egress_tests {
    use super::*;
    use crate::hooks::{parse_hooks, HooksError};
    use capabilities_core::EgressHow;
    use serde_json::json;

    fn stanza(value: &Value) -> Result<EgressStanza, HooksError> {
        parse_hooks(&json!({"protocol": 1, "egress_proxy": value}))
            .map(|hooks| hooks.egress_proxy.expect("the stanza parsed"))
    }

    #[test]
    fn the_arg_defaults_and_the_env_form_reads() {
        assert_eq!(
            stanza(&json!({"server": "chrome"})).unwrap(),
            EgressStanza {
                server: "chrome".to_owned(),
                how: EgressHow::Arg("--proxy-server={proxy}".to_owned()),
            }
        );
        assert_eq!(
            stanza(&json!({"server": "s", "arg": "--p={proxy}"}))
                .unwrap()
                .how,
            EgressHow::Arg("--p={proxy}".to_owned())
        );
        assert_eq!(
            stanza(&json!({"server": "s", "env": "HTTPS_PROXY"}))
                .unwrap()
                .how,
            EgressHow::Env("HTTPS_PROXY".to_owned())
        );
    }

    #[test]
    fn a_stanza_that_cannot_be_read_invalidates_the_declaration() {
        for bad in [
            json!("chrome"),
            json!({}),
            json!({"server": ""}),
            json!({"server": 3}),
            json!({"server": "s", "arg": "--proxy"}),
            json!({"server": "s", "arg": "--p={proxy}\n"}),
            json!({"server": "s", "arg": 1}),
            json!({"server": "s", "env": "not a name"}),
            json!({"server": "s", "env": "PLUGIN_DATA"}),
            json!({"server": "s", "arg": "--p={proxy}", "env": "HTTPS_PROXY"}),
            json!({"server": "s", "port": 80}),
        ] {
            assert!(
                matches!(stanza(&bad), Err(HooksError::EgressProxy(_))),
                "{bad}"
            );
        }
    }
}

#[cfg(test)]
mod tools_tests {
    use super::*;
    use crate::hooks::parse_hooks;
    use serde_json::json;

    fn hooks(tools: &Value) -> PluginHooks {
        parse_hooks(&json!({"protocol": 1, "tools": tools})).unwrap()
    }

    #[test]
    fn an_alias_reads_with_its_rename_map() {
        let read = hooks(&json!({
            "web_search": {"server": "exa", "tool": "web_search_exa",
                           "args": {"query": "query", "max_results": "numResults"}}
        }));
        assert!(read.refused_tools.is_empty(), "{:?}", read.refused_tools);
        assert_eq!(read.tools.len(), 1);
        assert_eq!(read.tools[0].tool, "web_search_exa");
        assert_eq!(read.tools[0].args["max_results"], "numResults");
    }

    /// A bad entry is refused alone and says why; the declaration, its hooks
    /// and its other stanzas still load.
    #[test]
    fn a_bad_entry_is_refused_alone() {
        let read = parse_hooks(&json!({
            "protocol": 1,
            "secrets": [{"server": "s", "env": "KEY", "label": "Key"}],
            "tools": {
                "web_fetch": {"server": "s", "tool": "t", "args": {}},
                "web_search": {"server": "s", "tool": "t", "args": {"max_results": "n"}}
            },
            "hooks": {"after_turn": {"command": ["./dev.lulu/log"]}}
        }))
        .unwrap();
        assert!(read.tools.is_empty());
        assert_eq!(read.refused_tools.len(), 2);
        assert!(read.refused_tools[0]
            .words()
            .starts_with("tools: \"web_fetch\" is not a canonical tool"));
        assert!(
            read.refused_tools[1]
                .reason
                .contains("does not map \"query\""),
            "{:?}",
            read.refused_tools
        );
        assert_eq!(read.secrets.len(), 1);
        assert_eq!(read.entries.len(), 1);

        let not_an_object = hooks(&json!(["web_search"]));
        assert_eq!(
            not_an_object.refused_tools[0].words(),
            "tools: it is not an object of canonical tool names"
        );

        // A name from the file reaches the row only quoted and cut.
        let long = format!("\u{1b}[31m{}", "x".repeat(500));
        let read = hooks(&json!({ long: {"server": "s", "tool": "t", "args": {}} }));
        let words = read.refused_tools[0].words();
        assert!(!words.contains('\u{1b}'), "{words:?}");
        assert!(words.len() < 200, "{words:?}");
        let read = hooks(&json!({"web_search":
            {"server": "s", "tool": "t", "args": {"query": "q"}, "\u{1b}]0;x\u{7}": 1}}));
        let words = read.refused_tools[0].words();
        assert!(words.contains("unknown field"), "{words:?}");
        assert!(!words.contains('\u{1b}'), "{words:?}");
    }
}

#[cfg(test)]
mod outside_sandbox_tests {
    use serde_json::{json, Value};

    use crate::hooks::{parse_hooks, HooksError, OutsideSandbox, MAX_OUTSIDE_SANDBOX_WHY};

    fn outside(value: &Value) -> Result<Vec<OutsideSandbox>, HooksError> {
        parse_hooks(&json!({"protocol": 1, "outside_sandbox": value}))
            .map(|hooks| hooks.outside_sandbox)
    }

    #[test]
    fn a_server_is_let_out_of_the_sandbox_with_why() {
        let read = outside(&json!([
            {"server": "chrome", "why": "  Chrome runs its own sandbox  "}
        ]))
        .unwrap();
        assert_eq!(
            read,
            [OutsideSandbox {
                server: "chrome".to_owned(),
                why: "Chrome runs its own sandbox".to_owned(),
            }]
        );
        assert!(outside(&json!([])).unwrap().is_empty());
        assert!(parse_hooks(&json!({"protocol": 1}))
            .unwrap()
            .outside_sandbox
            .is_empty());
    }

    /// A stanza lulu cannot read refuses the whole declaration: it might have
    /// named any server, so none of them starts.
    #[test]
    fn a_stanza_it_cannot_read_refuses_the_declaration() {
        let long = "x".repeat(MAX_OUTSIDE_SANDBOX_WHY + 1);
        for bad in [
            json!({"server": "chrome", "why": "a"}),
            json!(["chrome"]),
            json!([{"server": "chrome"}]),
            json!([{"server": "chrome", "why": "  "}]),
            json!([{"server": "chrome", "why": "two\nlines"}]),
            json!([{"server": "chrome", "why": long}]),
            json!([{"server": "", "why": "a"}]),
            json!([{"server": "chrome", "why": "a", "all": true}]),
            json!([{"server": "chrome", "why": "a"}, {"server": "chrome", "why": "b"}]),
        ] {
            match outside(&bad) {
                Err(HooksError::OutsideSandbox(_)) => {}
                other => panic!("{bad} gave {other:?}"),
            }
        }
    }
}
