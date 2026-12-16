//! A saved default reaches new sessions only: what a rebuild says and which choice is kept.

use super::*;

fn mode(default: &'static str) -> LiveSetting {
    LiveSetting::new("mode", vec!["manual", "auto", "bypass"], default)
}

fn effort(provider: &str, default: &'static str) -> LiveSetting {
    LiveSetting::new("effort", vec!["low", "high"], default).keyed(format!("effort.{provider}"))
}

fn tool(name: &str, description: &str) -> model::ToolDef {
    model::ToolDef {
        name: name.to_string(),
        description: description.to_string(),
        parameters: serde_json::json!({"type": "object"}),
        deferred: false,
        unlisted: false,
        group: None,
        display: None,
        guarded: Vec::new(),
        display_only: Vec::new(),
        owner: None,
        home_name: None,
    }
}

#[test]
fn a_rebuild_says_the_tools_it_added_removed_and_changed() {
    let before = [tool("read", "Read a file"), tool("web_search", "Search")];
    let after = [tool("read", "Read a text file"), tool("bash", "Run")];
    let Some(AgentEvent::ToolsChanged {
        added,
        removed,
        changed,
    }) = tools_changed(&before, &after)
    else {
        panic!("the tools changed");
    };
    assert_eq!(added, ["bash"]);
    assert_eq!(removed, ["web_search"]);
    assert_eq!(changed, ["read"]);
    assert!(tools_changed(&before, &before).is_none(), "nothing changed");
}

#[test]
fn only_a_default_that_changed_under_the_same_key_is_kept() {
    let before = [mode("auto"), effort("openai", "low")];
    let changed = changed_defaults(&before, &[mode("bypass"), effort("openai", "low")]);
    assert_eq!(changed, [mode("auto")]);
    // Another provider's effort is another setting: nothing to keep.
    assert!(changed_defaults(&[effort("openai", "low")], &[effort("groq", "high")]).is_empty());
}

#[test]
fn a_session_that_chose_nothing_keeps_the_old_default_and_one_that_chose_keeps_its_own() {
    let states = SessionStates::default();
    states.get("chose").set_live_setting("mode", "manual");
    let _ = states.get("follows");
    let events = keep_in(&states, &[mode("auto"), effort("openai", "low")]);

    assert_eq!(
        states.get("chose").live_setting("mode").as_deref(),
        Some("manual")
    );
    assert_eq!(
        states.get("follows").live_setting("mode").as_deref(),
        Some("auto")
    );
    assert_eq!(
        states
            .get("follows")
            .live_setting("effort.openai")
            .as_deref(),
        Some("low")
    );
    let said: Vec<_> = events
        .iter()
        .map(|event| match event {
            AgentEvent::SessionSettingKept {
                session_id,
                name,
                value,
                provider,
            } => (
                session_id.as_str(),
                name.as_str(),
                value.as_str(),
                provider.as_ref().map(model::ProviderName::as_str),
            ),
            other => panic!("{other:?}"),
        })
        .collect();
    assert!(
        said.contains(&("follows", "mode", "auto", None)),
        "{said:?}"
    );
    assert!(
        said.contains(&("follows", "effort", "low", Some("openai"))),
        "{said:?}"
    );
    assert!(
        said.contains(&("chose", "effort", "low", Some("openai"))),
        "{said:?}"
    );
    assert!(!said
        .iter()
        .any(|(id, name, ..)| *id == "chose" && *name == "mode"));
}
