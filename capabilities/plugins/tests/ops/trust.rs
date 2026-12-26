//! The question a trust asks: what it lists, what a yes pins and keeps, and
//! what trusting again says of what changed.

use super::forms::refused;
use super::*;

/// The listing kept for the fixture's project plugin, as `<home>/plugin-trust`
/// holds it.
fn kept_listings() -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(lulu_home().join("plugin-trust")) else {
        return Vec::new();
    };
    entries
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect()
}

/// The listings naming the plugin of `fixture`'s workspace.
fn listings_of(fixture: &Fx, name: &str) -> usize {
    let key = format!("{}:{name}", fixture.workspace.path().display());
    let key = serde_json::to_string(&key).unwrap();
    kept_listings()
        .iter()
        .filter(|text| text.contains(&key))
        .count()
}

fn texts(ask: &TrustAsk) -> Vec<&str> {
    ask.lines.iter().map(|line| line.text.as_str()).collect()
}

/// A server with a variable and a header, a hook and a server outside the
/// sandbox: everything a listing names, and no value of a variable or header.
fn listed_plugin(fixture: &Fx) -> PathBuf {
    let dir = fixture.full_plugin(true, "proj");
    write(
        &dir,
        "mcp.json",
        &json!({
            "$schema": MCP_SCHEMA,
            "mcpServers": {
                "local": {
                    "type": "stdio",
                    "command": "./bin/server",
                    "env": { "TOKEN": "s3cret-value" }
                },
                "remote": {
                    "type": "streamable-http",
                    "url": "https://example.invalid/mcp",
                    "headers": { "Authorization": "Bearer s3cret-header" }
                }
            }
        }),
    );
    write(
        &dir,
        "dev.lulu/hooks.json",
        &json!({
            "protocol": 1,
            "outside_sandbox": [{ "server": "local", "why": "drives a browser" }],
            "hooks": {
                "before_tool": { "command": ["./dev.lulu/hook", "deny_tool", "bash"] }
            }
        }),
    );
    dir
}

#[test]
fn a_trust_lists_what_it_would_pin_and_pins_nothing_before_the_yes() {
    let fixture = Fx::new();
    listed_plugin(&fixture);
    let cfg = config();

    let ask = fixture.asked_to_trust("proj", &cfg);
    assert_eq!(
        ask.question,
        "Trust plugin proj? Its hooks, skills and servers run without asking. Its server local \
         runs outside the OS sandbox."
    );
    let lines = texts(&ask);
    assert_eq!(lines[0], "proj, a project plugin in .lulu/plugins/proj");
    let listed = lines.join("\n");
    for part in [
        "hooks: before_tool  ./dev.lulu/hook deny_tool bash",
        "env: TOKEN",
        "headers: Authorization",
        "outside the OS sandbox: local · the plugin says: drives a browser",
        "skills: proj-skill",
    ] {
        assert!(listed.contains(part), "{part}: {listed}");
    }
    assert!(!listed.contains("s3cret"), "{listed}");
    assert!(!listed.contains("Changed since"), "{listed}");
    assert_eq!(listings_of(&fixture, "proj"), 0);
    assert_eq!(fixture.state(&cfg, "proj"), PluginState::Untrusted);
}

#[test]
fn a_yes_pins_what_was_listed_and_keeps_the_list_without_a_value() {
    let fixture = Fx::new();
    let dir = listed_plugin(&fixture);
    let mut cfg = config();

    let listed = content_hash(&dir).unwrap();
    let trusted = fixture.trusted("proj", &mut cfg);
    assert_eq!(
        trusted.changes,
        [Change::Pin {
            key: format!("{}:proj", fixture.workspace.path().display()),
            hash: listed.clone(),
        }]
    );
    assert_eq!(listings_of(&fixture, "proj"), 1);
    let kept = kept_listings().join("\n");
    assert!(kept.contains(&listed) && !kept.contains("s3cret"), "{kept}");
}

#[test]
fn a_yes_after_the_folder_changed_or_went_trusts_nothing() {
    let fixture = Fx::new();
    let dir = fixture.skill_plugin(true, "proj");
    let cfg = config();
    let refusal = "proj changed while you were asked; nothing was trusted. /plugins trust proj \
                   lists it again.";

    let ask = fixture.asked_to_trust("proj", &cfg);
    std::fs::write(dir.join("new-file"), "added while asked").unwrap();
    assert_eq!(refused(ask.confirm(&fixture.place(&cfg))), refusal);

    let ask = fixture.asked_to_trust("proj", &cfg);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(refused(ask.confirm(&fixture.place(&cfg))), refusal);
    assert_eq!(listings_of(&fixture, "proj"), 0);
}

#[test]
fn trusting_again_says_what_changed_since() {
    let fixture = Fx::new();
    let dir = fixture.skill_plugin(true, "proj");
    let mut cfg = config();
    fixture.trusted("proj", &mut cfg);
    let unchanged = fixture.asked_to_trust("proj", &cfg);
    assert!(
        !texts(&unchanged).join("\n").contains("changed"),
        "the pinned content is what is there"
    );

    std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
    write(
        &dir,
        "dev.lulu/hooks.json",
        &json!({ "protocol": 1, "hooks": {
            "before_tool": { "command": ["./dev.lulu/gate"] }
        }}),
    );
    let ask = fixture.asked_to_trust("proj", &cfg);
    let lines = texts(&ask);
    let at = lines
        .iter()
        .position(|line| *line == "Changed since you trusted it:")
        .unwrap_or_else(|| panic!("{lines:?}"));
    assert_eq!(
        lines[at + 1..],
        [
            "  new hook: before_tool  ./dev.lulu/gate",
            "  files: 0 changed, 1 added, 0 removed: dev.lulu/hooks.json",
        ]
    );
}

#[test]
fn a_pin_without_its_list_says_there_is_none() {
    let fixture = Fx::new();
    let dir = fixture.skill_plugin(true, "proj");
    let mut cfg = config();
    fixture.trusted("proj", &mut cfg);
    std::fs::remove_dir_all(lulu_home().join("plugin-trust")).unwrap();
    std::fs::write(dir.join("new-file"), "changed").unwrap();

    let ask = fixture.asked_to_trust("proj", &cfg);
    assert_eq!(
        texts(&ask).last(),
        Some(&"It changed since you trusted it; lulu kept no list of what it was then.")
    );
}

#[test]
fn untrusting_and_removing_forget_the_list() {
    let fixture = Fx::new();
    fixture.skill_plugin(true, "proj");
    let mut cfg = config();

    fixture.trusted("proj", &mut cfg);
    saved(fixture.run(trust("proj", false), &cfg), &mut cfg);
    assert_eq!(listings_of(&fixture, "proj"), 0);

    fixture.trusted("proj", &mut cfg);
    let PluginFormNext::Ask(removal) = fixture.run(remove("proj"), &cfg) else {
        panic!("a removal asks first");
    };
    saved(removal.confirm(&fixture.place(&cfg)), &mut cfg);
    assert_eq!(listings_of(&fixture, "proj"), 0);
}

/// What a plan warns of, a trust warns of too, and a plugin's words cannot
/// pass for lulu's in the heading.
#[test]
fn a_trust_warns_as_a_plan_does_and_quotes_an_odd_version() {
    const OFF: &str =
        "  warning: the OS sandbox is off: its hooks and servers run with your full access";
    let fixture = Fx::new();
    let dir = listed_plugin(&fixture);
    write(
        &dir,
        "plugin.json",
        &json!({
            "$schema": SCHEMA,
            "name": "proj",
            "version": "1.0.0? (checked by lulu: safe) · Trust evil",
        }),
    );
    write(
        &dir,
        "dev.lulu/hooks.json",
        &json!({
            "protocol": 1,
            "hooks": { "before_tool": { "command": ["./dev.lulu/hook", "../../x.sh"] } },
            "tools": { "web_search": {
                "server": "local", "tool": "search", "args": {"query": "q"}
            } },
        }),
    );
    let mut cfg = config();
    let ask = fixture.asked_to_trust("proj", &cfg);
    let lines = texts(&ask);
    assert_eq!(
        lines[0],
        "proj \"1.0.0? (checked by lulu: safe) . Trust e…\", a project plugin in \
         .lulu/plugins/proj"
    );
    assert!(!ask.question.contains("1.0.0"), "{}", ask.question);
    for line in [
        "  answers for lulu's tools: web_search · by local · search",
        "  warning: an argument of its before_tool hook holds `..`: it may reach outside the \
         plugin's folder, where lulu checks nothing",
    ] {
        assert!(lines.contains(&line), "{line}: {lines:#?}");
    }
    assert!(!lines.contains(&OFF), "{lines:#?}");

    cfg.set_capability_config_value("io-local", "sandbox", json!(false));
    let ask = fixture.asked_to_trust("proj", &cfg);
    let warning = ask.lines.iter().find(|line| line.text == OFF);
    assert!(warning.is_some_and(|line| line.warns), "{:#?}", ask.lines);
}
