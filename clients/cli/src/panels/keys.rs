//! The keys sheet (`/keys`, alias `/help`, `?` on an empty input):
//! every key of the keymap, grouped by where it works, then every command
//! of the catalog.
//! Nothing here is kept by hand: the keys come from the keymap's contexts
//! and the sheet's own bindings, the commands from `slash::palette`.
//! `enter` on a command runs it.

use std::sync::Arc;

use agent::Config;

use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::PanelAction;
use crate::keymap::{Action, Binding, Context, InputState, Keymap};
use crate::slash::Cmd;
use agent::config_writer::ConfigWriter;

/// A command row's id starts with this; a key row's with its group.
const COMMAND: &str = "/";

#[derive(Debug)]
pub(crate) struct KeysSheet {
    sheet: Sheet,
}

impl KeysSheet {
    /// `commands` is the catalog as the palette lists it.
    pub(crate) fn new(commands: &[Cmd]) -> Self {
        let mut rows = key_rows();
        let (builtin, skills): (Vec<&Cmd>, Vec<&Cmd>) = commands
            .iter()
            .partition(|command| crate::slash::is_builtin_verb(&command.name));
        for (group, commands) in [("Commands", builtin), ("Skills", skills)] {
            rows.extend(commands.into_iter().map(|command| {
                Row::action(
                    &format!("{COMMAND}{}", command.name),
                    &format!("/{}", command.name),
                    false,
                )
                .describe(&command.listed_description())
                .detail(&command.syntax())
                .in_group(group)
            }));
        }
        Self {
            sheet: Sheet::new("Keys", Scope::ReadOnly, rows)
                .read_only()
                .with_note("Type to find a key or a command; enter runs a command."),
        }
    }
}

/// Where each key works, and its keys: the input in every state, the file
/// picker, a sheet, a question, the detail view, each with the app keys only
/// it answers to, and last the app keys every one of them shares.
fn contexts() -> Vec<(&'static str, Vec<Binding>)> {
    let inputs: Vec<Keymap> = InputState::every().into_iter().map(Keymap::input).collect();
    // `esc` answers a question with its safe choice, or first closes the
    // sheet open over it (the esc ladder). An approval offers the
    // session choice when a rule can cover the call.
    let questions: Vec<Keymap> = [Action::Deny, Action::Close]
        .into_iter()
        .flat_map(|esc| [false, true].map(|session| Keymap::approval(esc, session)))
        .chain([Action::Keep, Action::Close].map(Keymap::confirmation))
        .chain([Action::KeepAsking, Action::Close].map(Keymap::trust_confirmation))
        .collect();
    let sheet = Keymap::sheet(super::sheet::KEYS.to_vec());
    let picker = Keymap::file_picker();
    // The detail view, and its search field open.
    let details = [false, true].map(Keymap::detail);
    let every = || {
        inputs
            .iter()
            .chain(&questions)
            .chain(&details)
            .chain([&sheet, &picker])
    };
    let everywhere: Vec<Binding> = inputs[0]
        .app_keys()
        .iter()
        .filter(|key| every().all(|keymap| keymap.app_keys().contains(key)))
        .copied()
        .collect();
    // A context's shown keys, then the app keys only it answers to.
    let keys = |keymaps: &[Keymap]| -> Vec<Binding> {
        let mut keys: Vec<Binding> = keymaps
            .iter()
            .flat_map(|keymap| [keymap.bindings(), keymap.choices()].concat())
            .collect();
        keys.extend(
            keymaps
                .iter()
                .flat_map(Keymap::app_keys)
                .filter(|key| !everywhere.contains(key)),
        );
        keys
    };
    vec![
        (Context::Input.name(), keys(&inputs)),
        (
            Context::FilePicker.name(),
            keys(std::slice::from_ref(&picker)),
        ),
        (Context::Sheet.name(), keys(std::slice::from_ref(&sheet))),
        (Context::Question.name(), keys(&questions)),
        (Context::Detail.name(), keys(&details)),
        ("Everywhere", everywhere),
    ]
}

/// One row per key and meaning in each group, in the order they are met.
fn key_rows() -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    for (group, bindings) in contexts() {
        for binding in bindings {
            let id = format!("{group}/{} {}", binding.label(), binding.action.words());
            if rows.iter().any(|row| row.id == id) {
                continue;
            }
            rows.push(
                Row::fact(&id, &binding.label(), None)
                    .describe(binding.action.words())
                    .in_group(group),
            );
        }
        // A field's caret moves are typing keys; no binding names
        // them. The input, a sheet's filter and field, the detail's search.
        if [Context::Input, Context::Sheet, Context::Detail]
            .iter()
            .any(|context| group == context.name())
        {
            for (key, words) in crate::keymap::CARET_KEYS {
                let words = if group == Context::Sheet.name() {
                    crate::keymap::sheet_caret_words(key, words)
                } else {
                    words
                };
                rows.push(
                    Row::fact(
                        &format!("{group}/{} {words}", key.label()),
                        &key.label(),
                        None,
                    )
                    .describe(words)
                    .in_group(group),
                );
            }
        }
        // Typing narrows a sheet's list; no binding names it.
        if group == Context::Sheet.name() {
            rows.push(
                Row::fact(&format!("{group}/letters"), "letters", None)
                    .describe("filter the list")
                    .in_group(group),
            );
        }
    }
    rows
}

impl SheetOwner for KeysSheet {
    fn sheet(&self) -> &Sheet {
        &self.sheet
    }

    fn sheet_mut(&mut self) -> &mut Sheet {
        &mut self.sheet
    }

    fn answer(
        &mut self,
        event: SheetEvent,
        _cfg: &mut Arc<Config>,
        _global_cfg: &mut Arc<Config>,
        _writer: &ConfigWriter,
    ) -> PanelAction {
        match event {
            SheetEvent::Run(id) if id.starts_with(COMMAND) => PanelAction::RunSlashCommand(id),
            SheetEvent::Close => PanelAction::Close,
            _ => PanelAction::None,
        }
    }
}

#[cfg(test)]
mod tests;
