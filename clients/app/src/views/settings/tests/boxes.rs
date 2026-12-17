//! Which text boxes a frame of each page draws, with what value, words when
//! empty and mask; which the field book keeps once a page is left; and what
//! a box holds across frames.

use super::*;
use crate::platform::Platform;

/// The boxes of a provider's form, as the first frame of `provider` draws
/// them: its name, its address (its default address the words when empty),
/// its key (masked) and its variable.
fn provider_form(name: &str, url: &str, url_unset: &str) -> Vec<BoxDrawn> {
    vec![
        boxed("p.env", "", "not set", false),
        boxed("p.key", "", "not set", true),
        boxed("p.name", name, "not set", false),
        boxed("p.url", url, url_unset, false),
    ]
}

/// The boxes of an MCP server's form, `extra` among them (by key).
fn server_form(name: &str, primary: &str, extra: &[BoxDrawn]) -> Vec<BoxDrawn> {
    let mut boxes = vec![
        boxed("i.mcp.map", "", "not set", false),
        boxed("i.mcp.mapfrom", "", "not set", false),
        boxed("i.mcp.name", name, "not set", false),
        boxed("i.mcp.primary", primary, "not set", false),
        boxed("i.mcp.secondary", "", "not set", false),
        boxed("i.mcp.startup", "", "10 seconds  default", false),
        boxed("i.mcp.tool", "", "30 seconds  default", false),
    ];
    boxes.extend_from_slice(extra);
    boxes.sort_by(|one, other| one.id.cmp(&other.id));
    boxes
}

#[gpui::test]
fn each_page_draws_its_boxes(cx: &mut TestAppContext) {
    let sheet = sheet_at(cx, &rich_config(), NavSection::Providers);
    sheet.script_lists(cx);
    let editor = Platform::current().editor_placeholder();
    let colour = |id: &str, value: &str| boxed(id, value, "#rrggbb", false);
    let pages = [
        (
            NavSection::Providers,
            provider_form("Local Ollama", "http://127.0.0.1:11434/v1", "not set"),
        ),
        (NavSection::Defaults, vec![]),
        (NavSection::Effort, vec![]),
        (
            NavSection::Context,
            vec![
                boxed("m.context-reply", "", "automatic · 8,192", false),
                boxed("m.context-thinking", "", "automatic · 2,048", false),
                boxed("m.context-window", "", "automatic", false),
            ],
        ),
        (NavSection::Permissions, vec![]),
        (
            NavSection::Security,
            vec![boxed(
                "i.set:io-local/sandbox_writable",
                "",
                "  default",
                false,
            )],
        ),
        (NavSection::Profiles, vec![]),
        (NavSection::Capabilities, vec![]),
        (
            NavSection::Skills,
            vec![boxed(skills::NAME_KEY, "", "review-pr", false)],
        ),
        (NavSection::Plugins, vec![]),
        (NavSection::Mcp, vec![]),
        (NavSection::WebSearch, vec![]),
        (
            NavSection::Editor,
            vec![boxed("a.editor", "", editor, false)],
        ),
        (
            NavSection::Appearance,
            vec![
                colour("a.accent", "#ff7033"),
                colour("a.background", "#161719"),
                colour("a.foreground", "#e3e4e6"),
            ],
        ),
        (
            NavSection::Logs,
            vec![
                boxed("a.endpoint", "", "not set", false),
                boxed("a.experiment", "", "not set", false),
            ],
        ),
    ];
    for (section, boxes) in pages {
        sheet.go(cx, section);
        assert_eq!(sheet.boxes(cx), boxes, "{section:?}");
    }
}

#[gpui::test]
fn a_providers_form_draws_four_boxes_whatever_its_protocol(cx: &mut TestAppContext) {
    let sheet = sheet_at(cx, &rich_config(), NavSection::Providers);
    sheet.show(
        cx,
        SettingsTarget::Provider(ProviderName::new("anthropic").unwrap()),
    );
    assert_eq!(sheet.boxes(cx), provider_form("anthropic", "", "default"));
    // A new provider's form: the boxes of the one before are shown the
    // config's value again, which a new provider has none of. Its key's box
    // says `saving…` while no key is written: a form with no name yet is
    // taken for the one whose key is busy when none is (today's behaviour;
    // 11b).
    sheet.click(cx, "providers-add");
    let mut new = provider_form("", "", "not set");
    new[1].placeholder = "saving…".to_string();
    assert_eq!(sheet.boxes(cx), new);
}

#[gpui::test]
fn an_open_server_draws_its_form_and_its_keys(cx: &mut TestAppContext) {
    let sheet = sheet_at(cx, &rich_config(), NavSection::Mcp);
    sheet.show(cx, SettingsTarget::Server("mine".to_string()));
    let key = boxed("i.key:mcp:mine:MINE_KEY", "", "Paste the key", true);
    assert_eq!(sheet.boxes(cx), server_form("mine", "my-server", &[key]));
    // An address has a token, masked, and no key of its own.
    sheet.show(cx, SettingsTarget::Server("web".to_string()));
    let token = boxed("i.mcp.token", "", "not set", true);
    assert_eq!(
        sheet.boxes(cx),
        server_form("web", "http://127.0.0.1:1", &[token])
    );
}

#[gpui::test]
fn an_expanded_capability_draws_its_text_settings(cx: &mut TestAppContext) {
    let sheet = sheet_at(cx, &rich_config(), NavSection::Capabilities);
    sheet.update(cx, |settings, _, cx| {
        settings.expand_capability("sample".to_string());
        cx.notify();
    });
    // The switch is no box; the secret's box is masked and starts empty.
    assert_eq!(
        sheet.boxes(cx),
        [
            boxed("i.set:sample/folder", "", "auto  default", false),
            boxed("i.set:sample/token", "", "not set", true),
        ]
    );
}

#[gpui::test]
fn the_plugins_panels_each_draw_their_box(cx: &mut TestAppContext) {
    let sheet = sheet_at(cx, &rich_config(), NavSection::Plugins);
    sheet.click(cx, "plugins-add");
    let add = "A name from the registry, a folder, or a git address";
    assert_eq!(sheet.boxes(cx), [boxed(plugins::ADD_KEY, "", add, false)]);
    sheet.click(cx, "plugins-add-menu");
    sheet.click(cx, "plugins-new");
    assert_eq!(
        sheet.boxes(cx),
        [boxed(plugins::NEW_KEY, "", "my-plugin", false)]
    );
}

/// The field book keeps every box a frame made, drawn or not: a page left
/// is not drawn, and its boxes stay for when it shows again.
#[gpui::test]
fn a_page_left_is_not_drawn_and_its_boxes_are_kept(cx: &mut TestAppContext) {
    let sheet = sheet_at(cx, &rich_config(), NavSection::Logs);
    sheet.go(cx, NavSection::Editor);
    assert_eq!(sheet.drawn(cx), ["a.editor"]);
    assert_eq!(
        sheet.read(cx, |settings, _| settings.boxes_held()),
        ["a.editor", "a.endpoint", "a.experiment"]
    );
    // A box that has the keyboard and is not drawn gives it back to the
    // sheet: none is being edited after.
    sheet.update(cx, |settings, window, cx| {
        let editor = settings.input_of("a.editor").unwrap();
        editor.update(cx, |state, cx| state.focus(window, cx));
    });
    let editing = |cx: &mut TestAppContext| {
        cx.update_window(sheet.opened.window.into(), |_, window, cx| {
            sheet.sheet.read(cx).editing(window, cx)
        })
        .unwrap()
    };
    assert!(editing(cx));
    sheet.update(cx, |settings, _, cx| {
        settings.section = NavSection::Logs;
        cx.notify();
    });
    assert!(!editing(cx), "the gone box gave the keyboard back");
}

/// What a box holds is what was typed, frame after frame: the value a page
/// passes is only what a new box starts with, until the config's value is
/// shown again (`resync_fields`, another provider chosen).
#[gpui::test]
fn a_typed_value_stays_until_the_configs_is_shown_again(cx: &mut TestAppContext) {
    let sheet = sheet_at(cx, &rich_config(), NavSection::Providers);
    let url = |cx: &mut TestAppContext| {
        let boxes = sheet.boxes(cx);
        boxes.into_iter().find(|drawn| drawn.id == "p.url").unwrap()
    };
    sheet.update(cx, |settings, window, cx| {
        let state = settings.input_of("p.url").unwrap();
        state.update(cx, |state, cx| state.set_value("typed", window, cx));
        cx.notify();
    });
    sheet.draw(cx);
    assert_eq!(url(cx).value, "typed");
    sheet.update(cx, |settings, _, cx| {
        settings.resync_fields("i.");
        cx.notify();
    });
    assert_eq!(
        url(cx).value,
        "typed",
        "another page's keys force nothing here"
    );
    sheet.update(cx, |settings, _, cx| {
        settings.resync_fields("p.");
        cx.notify();
    });
    assert_eq!(url(cx).value, "http://127.0.0.1:11434/v1");
    // A box left as the config shows it follows the config's value: the
    // next provider's address.
    sheet.show(
        cx,
        SettingsTarget::Provider(ProviderName::new("anthropic").unwrap()),
    );
    assert_eq!(url(cx).value, "");
}
