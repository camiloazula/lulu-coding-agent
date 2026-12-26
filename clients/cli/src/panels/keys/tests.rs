//! The keys sheet lists every key of the keymap and every catalog command,
//! read from the keymap and the catalog.

use crossterm::event::{KeyCode, KeyEvent};

use super::*;
use crate::format::Unset;
use crate::panels::sheet::{Row, RowKind};

/// Every `key action` pair the sheet lists, by group.
fn listed(sheet: &KeysSheet) -> Vec<(String, String, String)> {
    sheet
        .sheet
        .rows()
        .iter()
        .filter(|row| matches!(row.kind, RowKind::Value { .. }))
        .map(|row| {
            (
                row.group.clone().unwrap_or_default(),
                row.label.clone(),
                row.description.clone(),
            )
        })
        .collect()
}

fn assert_listed(listed: &[(String, String, String)], group: &str, binding: Binding) {
    let pair = (
        group.to_string(),
        binding.label(),
        binding.action.words().to_string(),
    );
    assert!(listed.contains(&pair), "{pair:?} is not listed");
}

/// A sheet in every state a sheet can be in: each row kind focused, with
/// and without tabs, deleting, saving defaults, loading, going back, read
/// only, editing a value and asking a question.
fn every_sheet_state() -> Vec<Sheet> {
    let rows = || {
        vec![
            Row::choice("choice", "Choice", true),
            Row::toggle("toggle", "Toggle", false),
            Row::value("value", "Value", Some("1"), Unset::Default(None)),
            Row::link("link", "Link", "x"),
            Row::action("run", "Run", false),
            Row::action("delete", "Delete", true),
            Row::locked("locked", "Locked"),
        ]
    };
    let mut sheets = Vec::new();
    let variants: [fn(Sheet) -> Sheet; 6] = [
        |sheet| sheet,
        |sheet| sheet.with_tabs(&["A", "B"], 0),
        |sheet| sheet.deleting().with_note("a note"),
        |sheet| sheet.loading().going_back(),
        |sheet| sheet.read_only().without_filter(),
        |sheet| sheet.deleting(),
    ];
    for variant in variants {
        for focus in ["choice", "toggle", "value", "link", "run", "delete"] {
            let mut sheet = variant(Sheet::new("T", Scope::Saved, rows()));
            sheet.set_focus(focus);
            sheets.push(sheet);
        }
    }
    let mut editing = Sheet::new("T", Scope::Saved, rows());
    editing.set_focus("value");
    editing.apply_key(KeyEvent::from(KeyCode::Enter));
    sheets.push(editing);
    // A secret field being edited, masked and shown: `ctrl+r show` / `hide`.
    for shown in [false, true] {
        let mut secret = Sheet::new(
            "T",
            Scope::Saved,
            vec![Row::value("key", "Key", None, Unset::Secret).secret()],
        );
        secret.apply_key(KeyEvent::from(KeyCode::Enter));
        if shown {
            secret.apply_key(KeyEvent::new(
                KeyCode::Char('r'),
                crossterm::event::KeyModifiers::CONTROL,
            ));
        }
        sheets.push(secret);
    }
    let mut asking = Sheet::new("T", Scope::Saved, rows());
    asking.set_focus("delete");
    asking.apply_key(KeyEvent::from(KeyCode::Enter));
    sheets.push(asking);
    let mut deleting = Sheet::new("T", Scope::Saved, rows()).deleting();
    deleting.set_focus("link");
    deleting.apply_key(KeyEvent::new(
        KeyCode::Char('d'),
        crossterm::event::KeyModifiers::CONTROL,
    ));
    sheets.push(deleting);
    // `ctrl+e`: offered by the whole sheet, or by one row.
    let mut provider = Sheet::new("T", Scope::Saved, rows()).editing_provider();
    provider.set_focus("choice");
    sheets.push(provider);
    let mut details = Sheet::new(
        "T",
        Scope::Saved,
        vec![
            Row::choice("choice", "Choice", true).editing_details(),
            Row::toggle("toggle", "Toggle", false),
        ],
    );
    details.set_focus("choice");
    sheets.push(details);
    // `tab`: an action row that completes into the input (a command).
    let mut completing = Sheet::new(
        "T",
        Scope::Saved,
        vec![Row::action("run", "Run", false).completing()],
    );
    completing.set_focus("run");
    sheets.push(completing);
    sheets
}

/// The input in each of its states, the file picker, a question, every
/// sheet state and the app keys of each: every binding is listed under its
/// context, and every row the sheet lists is one of them.
#[test]
fn the_keys_sheet_lists_every_key_of_the_keymap() {
    let sheet = KeysSheet::new(&[]);
    let listed = listed(&sheet);
    let mut expected: Vec<(String, String, String)> = Vec::new();
    let mut expect = |group: &str, binding: Binding| {
        assert_listed(&listed, group, binding);
        expected.push((
            group.to_string(),
            binding.label(),
            binding.action.words().to_string(),
        ));
    };

    // Each context's app keys, by the group that lists them.
    let mut app_keys: Vec<(&str, Vec<Binding>)> = Vec::new();
    // Every state of the input, as the sheet itself walks them.
    for state in InputState::every() {
        let keymap = Keymap::input(state);
        for binding in keymap.bindings() {
            expect("Input", *binding);
        }
        app_keys.push(("Input", keymap.app_keys().to_vec()));
    }
    let picker = Keymap::file_picker();
    for binding in picker.bindings() {
        expect("File picker", *binding);
    }
    app_keys.push(("File picker", picker.app_keys().to_vec()));
    let questions = [Action::Deny, Action::Close]
        .into_iter()
        .flat_map(|esc| [false, true].map(|session| Keymap::approval(esc, session)))
        .chain([Action::Keep, Action::Close].map(Keymap::confirmation))
        .chain([Action::KeepAsking, Action::Close].map(Keymap::trust_confirmation));
    for question in questions {
        for binding in question.bindings().iter().chain(question.choices()) {
            expect("Questions", *binding);
        }
        app_keys.push(("Questions", question.app_keys().to_vec()));
    }
    for searching in [false, true] {
        let detail = Keymap::detail(searching);
        for binding in detail.bindings() {
            expect("Detail view", *binding);
        }
        app_keys.push(("Detail view", detail.app_keys().to_vec()));
    }
    let mut emitted: Vec<Binding> = Vec::new();
    for state in every_sheet_state() {
        let keymap = state.keymap();
        for binding in keymap.bindings() {
            assert!(
                crate::panels::sheet::KEYS.contains(binding),
                "{binding:?} is not one of the sheet's keys"
            );
            expect("Sheets", *binding);
            emitted.push(*binding);
        }
        app_keys.push(("Sheets", keymap.app_keys().to_vec()));
    }
    // Both ways: every key the keys sheet lists for sheets is one some
    // sheet state offers.
    for binding in crate::panels::sheet::KEYS {
        assert!(
            emitted.contains(binding),
            "{binding:?} is listed but no sheet state offers it"
        );
    }
    for binding in crate::panels::sheet::KEYS {
        expect("Sheets", *binding);
    }
    // Only an app key every context answers to works everywhere; the rest
    // are listed under the contexts that have them.
    let shared = |binding: &Binding| app_keys.iter().all(|(_, keys)| keys.contains(binding));
    for (group, keys) in &app_keys {
        for binding in keys {
            expect(if shared(binding) { "Everywhere" } else { group }, *binding);
        }
    }
    let everywhere: Vec<&str> = listed
        .iter()
        .filter(|(group, _, _)| group == "Everywhere")
        .map(|(_, _, words)| words.as_str())
        .collect();
    for local in [Action::ClearScreen, Action::Detail] {
        assert!(
            !everywhere.contains(&local.words()),
            "{local:?} works only in the input and the file picker"
        );
    }
    assert!(everywhere.contains(&Action::Quit.words()));
    assert!(everywhere.contains(&Action::Interrupt.words()));
    // Typing: a sheet's letters filter; the input's and a field's typing is
    // the text itself.
    assert!(Sheet::new("T", Scope::Saved, Vec::new())
        .keymap()
        .is_typing(KeyEvent::from(KeyCode::Char('a'))));
    expected.push((
        "Sheets".to_string(),
        "letters".to_string(),
        "filter the list".to_string(),
    ));
    // The caret moves are typing keys every field accepts: the input, a
    // sheet's filter and field editor, the detail view's search; listed under
    // Input, Sheets and Detail.
    let input = Keymap::input(InputState::every()[0]);
    let filter = Sheet::new("T", Scope::Saved, Vec::new()).keymap();
    let field = crate::panels::sheet::field_keymap();
    let search = Keymap::detail(true);
    for (key, words) in crate::keymap::CARET_KEYS {
        for keymap in [&input, &filter, &field, &search] {
            assert!(keymap.is_typing(key.event()), "{}", key.label());
        }
        for group in ["Input", "Sheets", "Detail view"] {
            let words = if group == "Sheets" {
                crate::keymap::sheet_caret_words(key, words)
            } else {
                words
            };
            expected.push((group.to_string(), key.label(), words.to_string()));
        }
    }

    for row in &listed {
        assert!(
            expected.contains(row),
            "{row:?} is listed but no key does it"
        );
    }
}

/// `enter` is the one key that acts on a sheet's row: a toggle is
/// turned on or off with it, and no key the sheet lists is `space`.
#[test]
fn the_keys_sheet_lists_enter_as_the_toggles_key_and_no_space() {
    let listed = listed(&KeysSheet::new(&[]));
    assert!(listed.contains(&(
        "Sheets".to_string(),
        "enter".to_string(),
        Action::Toggle.words().to_string()
    )));
    for (group, keys, words) in &listed {
        assert!(
            !keys.split('/').any(|key| key == "space"),
            "{group}: `{keys} {words}`"
        );
    }
}

/// Every command of the catalog is a row that runs it, with its syntax on
/// the detail line; the agent's own commands (skills) have their group.
#[test]
fn the_keys_sheet_lists_every_catalog_command() {
    let mut commands: Vec<Cmd> = crate::slash::COMMANDS
        .iter()
        .map(|command| Cmd {
            name: command.name.to_string(),
            description: command.description.to_string(),
            usage: command.usage.to_string(),
            aliases: command.aliases.iter().map(ToString::to_string).collect(),
            shortcut: command.shortcut,
            keywords: Vec::new(),
        })
        .collect();
    commands.push(Cmd {
        name: "review".to_string(),
        description: "Review the diff".to_string(),
        usage: "path".to_string(),
        aliases: Vec::new(),
        shortcut: None,
        keywords: Vec::new(),
    });
    let mut sheet = KeysSheet::new(&commands);
    for command in &commands {
        let id = format!("/{}", command.name);
        let row = sheet
            .sheet
            .rows()
            .iter()
            .find(|row| row.id == id)
            .unwrap_or_else(|| panic!("{id} is not listed"))
            .clone();
        assert_eq!(row.label, id);
        assert_eq!(row.kind, RowKind::Action { destructive: false });
        assert_eq!(row.detail, command.syntax());
        assert_eq!(row.description, command.listed_description());
        let group = if command.name == "review" {
            "Skills"
        } else {
            "Commands"
        };
        assert_eq!(row.group.as_deref(), Some(group), "{id}");

        sheet.sheet.set_focus(&id);
        let cfg = Arc::new(Config::default());
        let mut global = Arc::clone(&cfg);
        let writer = ConfigWriter::test_sink();
        let action = SheetOwner::take_key(
            &mut sheet,
            KeyEvent::from(KeyCode::Enter),
            &mut cfg.clone(),
            &mut global,
            &writer,
        );
        assert!(
            matches!(&action, PanelAction::RunSlashCommand(run) if *run == id),
            "{id}: {action:?}"
        );
    }
}

/// `/expand` is listed with the key that does the same, read from the
/// keymap, and that key is listed under the input as `ctrl+o expand`: one
/// word for one action.
#[test]
fn the_keys_sheet_lists_expand_with_ctrl_o() {
    let app = crate::app::App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(Config::default()),
        Arc::new(Config::default()),
        None,
        Vec::new(),
    );
    let sheet = KeysSheet::new(&crate::slash::palette(&app));
    let row = sheet
        .sheet
        .rows()
        .iter()
        .find(|row| row.id == "/expand")
        .expect("/expand is listed");
    assert_eq!(row.group.as_deref(), Some("Commands"));
    assert_eq!(
        row.description,
        format!(
            "Open the last step in full: output, diff, reasoning · {}",
            crate::keymap::DETAIL.label()
        )
    );
    let listed = listed(&sheet);
    assert_listed(&listed, "Input", crate::keymap::DETAIL);
    assert!(listed.contains(&(
        "Input".to_string(),
        "ctrl+o".to_string(),
        "expand".to_string()
    )));
    // The key, then the alias: `description · key · alias: /x`.
    let keys = sheet
        .sheet
        .rows()
        .iter()
        .find(|row| row.id == "/keys")
        .expect("/keys is listed");
    assert_eq!(keys.description, "Every key and command · ? · alias: /help");
}

/// Keys are facts: `enter` on one does nothing, and the sheet opens on the
/// input's first key, the keys for the screen `?` came from.
#[test]
fn a_key_row_does_nothing_and_the_sheet_opens_on_the_input() {
    let mut sheet = KeysSheet::new(&[]);
    let focused = sheet.sheet.focused().unwrap().clone();
    assert_eq!(focused.group.as_deref(), Some("Input"));
    let keymap = sheet.sheet.keymap();
    assert_eq!(keymap.binding(Action::Edit), None);
    assert_eq!(keymap.binding(Action::Run), None);
    assert_eq!(
        sheet.sheet.apply_key(KeyEvent::from(KeyCode::Enter)),
        SheetEvent::None
    );
}
