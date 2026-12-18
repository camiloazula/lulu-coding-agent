//! The MCP sheet (§10 `/mcp`): the Model Context Protocol servers in the
//! global config, and a sub-screen editing one of them.
//!
//! The list shows each server as a link (its transport and trust, and how
//! it is doing), then the actions: add a stdio or an HTTP server, reload
//! the config, disconnect every server. A server's sub-screen is a form:
//! its name, its transport (a choice), the fields of that transport, its
//! trust, its timeouts, and a delete that asks first. Every change is saved
//! at once and reloads MCP.
//!
//! What the servers are, what the list and the form say, and every change
//! are `agent::mcp_config`'s, the same the app's window uses; this draws
//! them as rows.

use std::sync::Arc;

use agent::capabilities_core::{SecretEnv, ServerSecrets};
use agent::mcp_config::{self, ServerField, ServerFormField, ServerFormKind, SECONDS_UNIT};
use agent::server_keys::{KeyBook, KeyRow};
use agent::Config;

use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::PanelAction;
use crate::format::Unset;
use agent::config_writer::ConfigWriter;

/// The list's row ids: a server's starts with [`SERVER`], then the actions.
const SERVER: &str = "server:";
const ADD_STDIO: &str = "add-stdio";
const ADD_HTTP: &str = "add-http";
const RELOAD: &str = "reload";
const DISCONNECT: &str = "disconnect";

/// A server form's row ids.
const NAME: &str = "name";
const STDIO: &str = "stdio";
const HTTP: &str = "http";
/// The command (stdio) or the URL (HTTP).
const PRIMARY: &str = "primary";
/// The bearer token itself (HTTP).
const TOKEN: &str = "token";
/// The arguments (stdio) or the bearer token's variable (HTTP).
const SECONDARY: &str = "secondary";
/// The environment (stdio) or the headers (HTTP).
const MAP: &str = "map";
/// Where the environment (stdio) or the headers (HTTP) come from.
const MAP_FROM: &str = "map-from";
const TRUSTED: &str = "trusted";
const STARTUP: &str = "startup";
const TOOL_TIMEOUT: &str = "tool-timeout";
const DELETE: &str = "delete";

/// The row id of a typed field.
const fn field_id(field: ServerField) -> &'static str {
    match field {
        ServerField::Name => NAME,
        ServerField::Primary => PRIMARY,
        ServerField::BearerToken => TOKEN,
        ServerField::Secondary => SECONDARY,
        ServerField::Map => MAP,
        ServerField::MapFrom => MAP_FROM,
        ServerField::StartupTimeout => STARTUP,
        ServerField::ToolTimeout => TOOL_TIMEOUT,
    }
}

/// The typed field a row id names.
fn field_of(row: &str) -> Option<ServerField> {
    Some(match row {
        NAME => ServerField::Name,
        PRIMARY => ServerField::Primary,
        TOKEN => ServerField::BearerToken,
        SECONDARY => ServerField::Secondary,
        MAP => ServerField::Map,
        MAP_FROM => ServerField::MapFrom,
        STARTUP => ServerField::StartupTimeout,
        TOOL_TIMEOUT => ServerField::ToolTimeout,
        _ => return None,
    })
}

#[derive(Debug)]
pub(crate) struct McpSheet {
    mcp: Arc<capability_mcp::McpCapability>,
    /// The server list.
    list: Sheet,
    /// The server being edited, and its form over the list.
    form: Option<(String, Sheet)>,
    /// Where the keys servers are owed are kept: with none (a sheet built
    /// bare) no server shows key rows.
    keys: Option<KeyBook>,
    /// The servers plugins bundle that are owed keys: listed beside the
    /// configured ones, each a form of its key rows.
    plugin_servers: Vec<ServerSecrets>,
}

/// What was typed in a field of a server's form: the server, the field's
/// row and the text.
struct TypedField<'a> {
    server: &'a str,
    row: &'a str,
    text: &'a str,
}

impl McpSheet {
    /// `global_cfg` is where the servers live: MCP is configured globally.
    pub(crate) fn new(mcp: Arc<capability_mcp::McpCapability>, global_cfg: &Config) -> Self {
        let list = Sheet::new(
            mcp_config::LIST_TITLE,
            Scope::Saved,
            list_rows(&mcp, global_cfg, &[]),
        )
        .with_note(mcp_config::LIST_NOTE);
        Self {
            mcp,
            list,
            form: None,
            keys: None,
            plugin_servers: Vec::new(),
        }
    }

    /// The name people read for server `id`: the name MCP gave it when it is
    /// loaded, else the one it would give (a plugin's main server goes by the
    /// plugin's name, every other by its id).
    fn name_of(&self, id: &str, global_cfg: &Config) -> String {
        let plugin = self
            .plugin_servers
            .iter()
            .find(|server| server.server == id)
            .and_then(|server| server.plugin.as_deref());
        let statuses = self.mcp.server_statuses();
        let status = statuses.iter().find(|status| status.id == id);
        mcp_config::server_name(id, plugin, status, global_cfg)
    }

    /// Open the form of server `id`, titled with its name.
    fn open(&mut self, id: &str, global_cfg: &Config) {
        let form = Sheet::new(
            &mcp_config::form_title(&self.name_of(id, global_cfg)),
            Scope::Saved,
            self.form_rows(id, global_cfg),
        )
        .going_back();
        self.form = Some((id.to_string(), form));
    }

    /// Close the open server form; whether one was open. Nested under the
    /// integrations page, `esc` on the server list goes back to that page.
    pub(crate) fn back(&mut self) -> bool {
        self.form.take().is_some()
    }

    fn rebuild(&mut self, global_cfg: &Config) {
        self.list.set_rows(self.list_rows(global_cfg));
        let rows = self
            .form
            .as_ref()
            .map(|(id, _)| self.form_rows(id, global_cfg));
        if let (Some((_, form)), Some(rows)) = (&mut self.form, rows) {
            form.set_rows(rows);
        }
    }

    /// Enter on a list row: open a server, add one, or run an action.
    fn run(
        &mut self,
        row: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        match row {
            ADD_STDIO => self.add_server(cfg, global_cfg, writer, mcp_config::STDIO),
            ADD_HTTP => self.add_server(cfg, global_cfg, writer, mcp_config::HTTP),
            RELOAD => PanelAction::McpReload,
            DISCONNECT => PanelAction::McpDisconnect,
            DELETE => self.delete_server(cfg, global_cfg, writer),
            _ if super::server_keys::is_action(row) => self.allow_key(row, cfg, global_cfg, writer),
            _ => PanelAction::None,
        }
    }

    /// `Use $VAR` or `Stop using $VAR` on a key: the one shared allowance,
    /// written to the user's own config; the servers start again with it.
    fn allow_key(
        &self,
        row: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let Some(keys) = &self.keys else {
            return PanelAction::None;
        };
        let env = SecretEnv::of_config(global_cfg);
        let declared = self.declared(global_cfg);
        let keys = super::server_keys::rows(&declared, keys, &env);
        match super::server_keys::run_action(&keys, row, cfg, global_cfg, writer) {
            Some(said) => PanelAction::McpReloadWithMessage(said),
            None => PanelAction::None,
        }
    }

    fn add_server(
        &mut self,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
        transport: &'static str,
    ) -> PanelAction {
        let id = mcp_config::add_server(cfg, global_cfg, writer, transport);
        self.list.set_rows(self.list_rows(global_cfg));
        self.list.set_focus(&format!("{SERVER}{id}"));
        self.open(&id, global_cfg);
        if let Some((_, form)) = &mut self.form {
            form.set_focus(PRIMARY);
        }
        PanelAction::McpReloadWithMessage(mcp_config::added_notice(&id))
    }

    fn delete_server(
        &mut self,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let Some((id, _)) = self.form.take() else {
            return PanelAction::None;
        };
        let message = mcp_config::delete_server(&id, cfg, global_cfg, writer);
        self.rebuild(global_cfg);
        PanelAction::McpReloadWithMessage(message)
    }

    /// Enter on a transport: switch the server to it.
    fn set_transport(
        id: &str,
        next: &'static str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        if mcp_config::set_transport(id, next, cfg, global_cfg, writer) {
            PanelAction::McpReloadWithMessage(mcp_config::transport_notice(next))
        } else {
            PanelAction::None
        }
    }

    fn toggle_trusted(
        id: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        PanelAction::McpReloadWithMessage(mcp_config::toggle_trusted(id, cfg, global_cfg, writer))
    }

    /// Enter in the field editor: the field's new text, saved.
    fn save(
        &mut self,
        typed: &TypedField<'_>,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let Some(field) = field_of(typed.row) else {
            return PanelAction::None;
        };
        match mcp_config::save_field(typed.server, field, typed.text, cfg, global_cfg, writer) {
            Err(refusal) => PanelAction::Message(refusal.to_string()),
            Ok(None) => PanelAction::None,
            Ok(Some(saved)) => {
                if let Some(new_id) = &saved.renamed_to {
                    self.follow_rename(new_id, global_cfg);
                }
                PanelAction::McpReloadWithMessage(saved.message)
            }
        }
    }

    /// The form follows the server under its new name, on the next row.
    fn follow_rename(&mut self, new_id: &str, global_cfg: &Config) {
        let focus = self
            .form
            .as_ref()
            .and_then(|(_, form)| form.focused())
            .map(|row| row.id.clone());
        self.list.set_rows(self.list_rows(global_cfg));
        self.list.set_focus(&format!("{SERVER}{new_id}"));
        self.open(new_id, global_cfg);
        if let (Some((_, form)), Some(focus)) = (&mut self.form, focus) {
            form.set_focus(&focus);
        }
    }
}

/// How many servers the global config holds.
pub(crate) fn server_count(global_cfg: &Config) -> usize {
    mcp_config::server_count(global_cfg)
}

/// Each server, a link to its form, then the actions. `plugin_servers` are the
/// servers plugins bundle that are owed keys, listed after the configured ones.
fn list_rows(
    mcp: &capability_mcp::McpCapability,
    global_cfg: &Config,
    plugin_servers: &[ServerSecrets],
) -> Vec<Row> {
    let statuses = mcp.server_statuses();
    let configured = mcp_config::server_ids(global_cfg)
        .into_iter()
        .map(|id| (id, None));
    let bundled = plugin_servers
        .iter()
        .map(|server| (server.server.clone(), server.plugin.as_deref()));
    let mut rows: Vec<Row> = configured
        .chain(bundled)
        .map(|(id, plugin)| {
            let status = statuses.iter().find(|server| server.id == id);
            server_row(&id, plugin, status, global_cfg)
        })
        .collect();
    rows.extend([
        Row::action(ADD_STDIO, mcp_config::ADD_STDIO_LABEL, false)
            .detail(mcp_config::ADD_STDIO_DETAIL),
        Row::action(ADD_HTTP, mcp_config::ADD_HTTP_LABEL, false)
            .detail(mcp_config::ADD_HTTP_DETAIL),
        Row::action(RELOAD, mcp_config::RELOAD_LABEL, false),
        Row::action(DISCONNECT, mcp_config::DISCONNECT_LABEL, false)
            .detail(mcp_config::DISCONNECT_DETAIL),
    ]);
    rows
}

/// Server `id`'s link, labelled with the name people read for it (`plugin` is
/// the plugin that declared it): its transport and trust, and how it is doing
/// as `status` has it (`None`: not loaded yet). A server that failed says
/// `error` in `err`, the error on its detail line. The row's own id stays the
/// server's id: it is what the form edits.
fn server_row(
    id: &str,
    plugin: Option<&str>,
    status: Option<&capability_mcp::McpServerStatus>,
    global_cfg: &Config,
) -> Row {
    let state = mcp_config::server_state(id, status, global_cfg);
    let name = mcp_config::server_name(id, plugin, status, global_cfg);
    let row = Row::link(&format!("{SERVER}{id}"), &name, state.state)
        .describe(&state.describe())
        .detail(&state.detail);
    if state.failed {
        row.failing()
    } else {
        row
    }
}

impl McpSheet {
    /// The sheet with the keys servers are owed read from `keys`, and the
    /// servers plugins bundle that are owed some (`plugin_servers`).
    pub(crate) fn with_keys(
        mut self,
        keys: KeyBook,
        plugin_servers: Vec<ServerSecrets>,
        global_cfg: &Config,
    ) -> Self {
        self.keys = Some(keys);
        self.plugin_servers = plugin_servers;
        self.rebuild(global_cfg);
        self
    }

    fn list_rows(&self, global_cfg: &Config) -> Vec<Row> {
        list_rows(&self.mcp, global_cfg, &self.plugin_servers)
    }

    /// Every key declared by a server the user configured or a plugin bundles.
    fn declared(&self, global_cfg: &Config) -> Vec<ServerSecrets> {
        let mut declared = mcp_config::server_secrets(global_cfg);
        declared.extend(self.plugin_servers.iter().cloned());
        declared
    }

    /// The key rows of server `id`, in the order it declares them.
    fn key_rows_of(&self, id: &str, global_cfg: &Config) -> Vec<KeyRow> {
        let Some(keys) = &self.keys else {
            return Vec::new();
        };
        let declared: Vec<ServerSecrets> = self
            .declared(global_cfg)
            .into_iter()
            .filter(|server| server.server == id)
            .collect();
        super::server_keys::rows(&declared, keys, &SecretEnv::of_config(global_cfg))
    }

    /// Server `id`'s form: every field of its transport, and a row for each
    /// key it is owed just before the delete. A plugin's server is no
    /// configured one: its form is its keys.
    fn form_rows(&self, id: &str, global_cfg: &Config) -> Vec<Row> {
        let mut keys = self
            .key_rows_of(id, global_cfg)
            .into_iter()
            .flat_map(|key| {
                let mut rows = vec![super::server_keys::row(&key)];
                rows.extend(super::server_keys::actions(&key));
                rows
            });
        let Some(form) = mcp_config::server_form(global_cfg, id) else {
            return keys.collect();
        };
        let mut rows = Vec::new();
        for field in form.fields {
            if matches!(field.kind, ServerFormKind::Delete { .. }) {
                rows.extend(keys.by_ref());
            }
            rows.push(form_row(field));
        }
        rows.extend(keys);
        rows
    }

    /// Enter in a key's editor: the one shared edit of the key.
    fn edit_key(&self, row: &str, typed: &str, global_cfg: &Config) -> PanelAction {
        let Some(keys) = &self.keys else {
            return PanelAction::None;
        };
        super::server_keys::edit(
            &self.declared(global_cfg),
            keys,
            &SecretEnv::of_config(global_cfg),
            row,
            typed,
        )
    }

    /// Open the form of server `id` with its first key row focused, as
    /// `ctrl+e` on a plugin in `/websearch` does.
    pub(crate) fn open_keys_of(&mut self, id: &str, global_cfg: &Config) {
        self.open(id, global_cfg);
        let first = self.key_rows_of(id, global_cfg).first().map(KeyRow::id);
        if let (Some((_, form)), Some(first)) = (&mut self.form, first) {
            form.set_focus(&first);
        }
    }
}

/// A form field's row.
fn form_row(field: ServerFormField) -> Row {
    let ServerFormField {
        kind,
        label,
        value,
        detail,
    } = field;
    let stored = Some(value).filter(|value| !value.is_empty());
    let row = match kind {
        ServerFormKind::Text { field, secret } => {
            let row = Row::value(field_id(field), &label, stored.as_deref(), Unset::NotSet);
            // A secret's edit starts empty and masked, and a paste lands in it.
            if secret {
                row.secret()
            } else {
                row
            }
        }
        ServerFormKind::Transport { transport, chosen } => {
            let id = if transport == mcp_config::HTTP {
                HTTP
            } else {
                STDIO
            };
            // A transport says what it is beside its name, not under it.
            return Row::choice(id, &label, chosen).describe(&detail);
        }
        ServerFormKind::Trusted { on } => Row::toggle(TRUSTED, &label, on),
        ServerFormKind::Seconds {
            field,
            default_words,
            ..
        } => Row::value(
            field_id(field),
            &label,
            stored.as_deref(),
            Unset::Default(Some(&default_words)),
        )
        .unit(SECONDS_UNIT),
        ServerFormKind::Delete { asking } => {
            return Row::action(DELETE, &label, true).asking(&asking);
        }
    };
    if detail.is_empty() {
        row
    } else {
        row.detail(&detail)
    }
}

impl SheetOwner for McpSheet {
    fn sheet(&self) -> &Sheet {
        self.form.as_ref().map_or(&self.list, |(_, form)| form)
    }

    fn sheet_mut(&mut self) -> &mut Sheet {
        match &mut self.form {
            Some((_, form)) => form,
            None => &mut self.list,
        }
    }

    fn refresh(&mut self, _cfg: &Config, global_cfg: &Config) {
        self.rebuild(global_cfg);
    }

    fn answer(
        &mut self,
        event: SheetEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let editing = self.form.as_ref().map(|(id, _)| id.clone());
        let action = match (event, editing) {
            (SheetEvent::Close, _) => return PanelAction::Close,
            (SheetEvent::Back, _) => {
                self.form = None;
                PanelAction::None
            }
            (SheetEvent::Open(row), None) => {
                if let Some(id) = row.strip_prefix(SERVER) {
                    self.open(id, global_cfg);
                }
                PanelAction::None
            }
            (SheetEvent::Run(row), _) => self.run(&row, cfg, global_cfg, writer),
            (SheetEvent::Choose(row), Some(id)) => {
                let next = if row == HTTP {
                    mcp_config::HTTP
                } else {
                    mcp_config::STDIO
                };
                Self::set_transport(&id, next, cfg, global_cfg, writer)
            }
            (SheetEvent::Toggle(row), Some(id)) if row == TRUSTED => {
                Self::toggle_trusted(&id, cfg, global_cfg, writer)
            }
            (SheetEvent::Save { row, value }, Some(_))
                if row.starts_with(agent::server_keys::KEY_ROW) =>
            {
                self.edit_key(&row, &value, global_cfg)
            }
            (SheetEvent::Save { row, value }, Some(id)) => {
                let typed = TypedField {
                    server: &id,
                    row: &row,
                    text: &value,
                };
                self.save(&typed, cfg, global_cfg, writer)
            }
            _ => PanelAction::None,
        };
        self.rebuild(global_cfg);
        action
    }
}

#[cfg(test)]
mod tests;
