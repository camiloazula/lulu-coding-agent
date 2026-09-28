//! The keys sheet (§10 `/help`, `?` on an empty input): every key of the
//! keymap, grouped by where it works, then every command of the catalog.
//! Nothing here is kept by hand: the keys come from the keymap's contexts
//! and the sheet's own bindings, the commands from `slash::palette`.
//! `enter` on a command runs it.

use std::sync::Arc;

use agent::Config;

use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::PanelAction;
use crate::config_writer::ConfigWriter;
use crate::keymap::{Action, Binding, Context, InputState, Keymap};
use crate::slash::Cmd;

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
                .describe(&command.description_with_aliases())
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
/// picker, a sheet, a question, and the app keys every screen shares.
fn contexts() -> Vec<(&'static str, Vec<Binding>)> {
    let mut input = Vec::new();
    for bits in 0..16u8 {
        let state = InputState {
            running: bits & 1 != 0,
            empty: bits & 2 != 0,
            commands_open: bits & 4 != 0,
            history: bits & 8 != 0,
        };
        input.extend_from_slice(Keymap::input(state).bindings());
    }
    // `esc` answers a question with its safe choice, or first closes the
    // sheet open over it (the esc ladder, §6.2).
    let question = [Action::Deny, Action::Close]
        .into_iter()
        .flat_map(|esc| Keymap::question(esc).bindings().to_vec())
        .collect();
    vec![
        (Context::Input.name(), input),
        (
            Context::FilePicker.name(),
            Keymap::file_picker().bindings().to_vec(),
        ),
        (Context::Sheet.name(), super::sheet::KEYS.to_vec()),
        (Context::Question.name(), question),
        (
            "Everywhere",
            Keymap::input(InputState::default()).app_keys().to_vec(),
        ),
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
        // Typing narrows a sheet's list (§6.1); no binding names it.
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
