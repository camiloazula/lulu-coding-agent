use crate::format::Unset;
use crate::panels::{inset_panel_content, prefix_span, set_cursor_at_field_end};
use crate::runtime::terminal::Frame;
use crate::theme::theme;
use agent::Config;
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
};

use super::{
    array_to_text, bool_display, edit_field_line, map_to_text, pad, render_hints,
    render_table_list, server_bool, server_bool_from_object, server_ids, server_object,
    server_str_value, server_transport, server_u64_from_object, split_panel, text_value, McpPanel,
    Mode, EDIT_BACK, EDIT_DELETE, EDIT_ID, EDIT_MAP, EDIT_MAP_FROM, EDIT_PRIMARY, EDIT_ROW_COUNT,
    EDIT_SECONDARY, EDIT_STARTUP, EDIT_TOOL_TIMEOUT, EDIT_TRANSPORT, EDIT_TRUSTED, LABEL_W,
    LIST_ACTION_COUNT, LIST_ADD_HTTP, LIST_ADD_STDIO, LIST_DISCONNECT, LIST_RELOAD,
};

impl McpPanel {
    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config) {
        match &self.mode {
            Mode::List => self.render_list(frame, area, cfg),
            Mode::Edit { server_id } => self.render_editor(frame, area, cfg, server_id),
        }
    }

    fn render_list(&self, frame: &mut Frame, area: Rect, cfg: &Config) {
        let (body, footer) = split_panel(area);
        let servers = self.mcp.server_statuses();
        let ids = server_ids(cfg);
        let count = ids.len() + LIST_ACTION_COUNT;
        let selected = self.idx.min(count.saturating_sub(1));
        render_table_list(frame, body, count, selected, |i, is_sel| {
            if let Some(id) = ids.get(i) {
                let status = servers.iter().find(|server| server.id == *id);
                let connected =
                    status.map_or("new", |server| if server.connected { "on " } else { "off" });
                let transport =
                    status.map_or_else(|| server_transport(cfg, id), |server| server.transport);
                let trusted = status.map_or_else(
                    || server_bool(cfg, id, "trusted", false),
                    |server| server.trusted,
                );
                let state = status.map_or_else(
                    || "not loaded".to_string(),
                    |server| {
                        if server.connected {
                            server
                                .implementation
                                .as_deref()
                                .unwrap_or(server.status.as_str())
                                .to_string()
                        } else {
                            server.status.clone()
                        }
                    },
                );
                let state_color = state_color(&state);
                let trust = if trusted { "trusted" } else { "untrusted" };
                return Line::from(vec![
                    prefix_span(is_sel),
                    Span::styled(format!("{connected} "), Style::default().fg(theme().accent)),
                    Span::styled(
                        pad(id, 18),
                        Style::default()
                            .fg(if is_sel { theme().accent } else { theme().text })
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(pad(transport, 8), Style::default().fg(theme().muted)),
                    Span::styled(pad(trust, 10), Style::default().fg(theme().hint)),
                    Span::styled(state, Style::default().fg(state_color)),
                ]);
            }

            let action = i - ids.len();
            let label = match action {
                LIST_ADD_STDIO => "Add stdio server",
                LIST_ADD_HTTP => "Add HTTP server",
                LIST_RELOAD => "Reload MCP config",
                LIST_DISCONNECT => "Disconnect all MCP",
                _ => "",
            };
            Line::from(vec![
                prefix_span(is_sel),
                Span::styled(
                    label.to_string(),
                    Style::default()
                        .fg(if is_sel { theme().accent } else { theme().text })
                        .add_modifier(Modifier::BOLD),
                ),
            ])
        });

        render_hints(
            frame,
            footer,
            &[
                ("↑↓", "navigate"),
                ("↵", "edit / run"),
                ("→", "edit"),
                ("a", "add stdio"),
                ("h", "add http"),
                ("r", "reload"),
                ("d", "disconnect"),
                ("esc", "close"),
            ],
        );
    }

    fn render_editor(&self, frame: &mut Frame, area: Rect, cfg: &Config, server_id: &str) {
        let (body, footer) = split_panel(area);
        let Some(server) = server_object(cfg, server_id) else {
            frame.render_widget(
                ratatui::widgets::Paragraph::new(Line::from(Span::styled(
                    "Server was removed.",
                    Style::default().fg(theme().err),
                ))),
                inset_panel_content(body),
            );
            render_hints(frame, footer, &[("esc", "back")]);
            return;
        };
        let transport = server_str_value(server, "transport", "stdio");
        let is_http = transport == "http";
        let row_width = body.width as usize;
        let selected = self.idx.min(EDIT_ROW_COUNT - 1);
        render_table_list(
            frame,
            body,
            EDIT_ROW_COUNT,
            selected,
            |row, is_sel| match row {
                EDIT_BACK => action_line("Back to MCP servers", is_sel),
                EDIT_ID => self.field_line("Server id", server_id, is_sel, row_width),
                EDIT_TRANSPORT => self.field_line("Transport", transport, is_sel, row_width),
                EDIT_PRIMARY => {
                    if is_http {
                        self.field_line(
                            "URL",
                            server_str_value(server, "url", ""),
                            is_sel,
                            row_width,
                        )
                    } else {
                        self.field_line(
                            "Command",
                            server_str_value(server, "command", ""),
                            is_sel,
                            row_width,
                        )
                    }
                }
                EDIT_SECONDARY => {
                    if is_http {
                        self.field_line(
                            "Bearer env",
                            server_str_value(server, "bearer_token_env", ""),
                            is_sel,
                            row_width,
                        )
                    } else {
                        self.field_line(
                            "Args",
                            &array_to_text(server.get("args")),
                            is_sel,
                            row_width,
                        )
                    }
                }
                EDIT_MAP => {
                    if is_http {
                        self.field_line(
                            "Headers",
                            &map_to_text(server.get("headers")),
                            is_sel,
                            row_width,
                        )
                    } else {
                        self.field_line("Env", &map_to_text(server.get("env")), is_sel, row_width)
                    }
                }
                EDIT_MAP_FROM => {
                    if is_http {
                        self.field_line(
                            "Headers from",
                            &map_to_text(server.get("headers_from")),
                            is_sel,
                            row_width,
                        )
                    } else {
                        self.field_line(
                            "Env from",
                            &map_to_text(server.get("env_from")),
                            is_sel,
                            row_width,
                        )
                    }
                }
                EDIT_TRUSTED => {
                    let (value, color) =
                        bool_display(server_bool_from_object(server, "trusted", false));
                    edit_field_line("Trusted", LABEL_W, is_sel, false, value, color, row_width)
                }
                EDIT_STARTUP => self.field_line(
                    "Startup sec",
                    &server_u64_from_object(server, "startup_timeout_secs", 10).to_string(),
                    is_sel,
                    row_width,
                ),
                EDIT_TOOL_TIMEOUT => self.field_line(
                    "Tool sec",
                    &server_u64_from_object(server, "tool_timeout_secs", 30).to_string(),
                    is_sel,
                    row_width,
                ),
                EDIT_DELETE => action_line("Delete server", is_sel),
                _ => Line::default(),
            },
        );

        if let Some(buf) = &self.edit_buffer {
            set_cursor_at_field_end(frame, body, self.idx, buf, LABEL_W);
        }

        if self.edit_buffer.is_some() {
            render_hints(frame, footer, &[("↵", "save"), ("esc", "cancel edit")]);
        } else {
            render_hints(
                frame,
                footer,
                &[
                    ("↑↓", "navigate"),
                    ("↵/space", "edit / toggle"),
                    ("del", "delete"),
                    ("esc/←", "back"),
                ],
            );
        }
    }

    fn field_line(
        &self,
        label: &str,
        stored: &str,
        is_sel: bool,
        row_width: usize,
    ) -> Line<'static> {
        let buf = self.edit_buffer.as_ref().filter(|_| is_sel);
        let (value, color) = text_value(stored, buf, &Unset::NotSet.render());
        edit_field_line(
            label,
            LABEL_W,
            is_sel,
            buf.is_some(),
            value,
            color,
            row_width,
        )
    }
}

fn action_line(label: &str, is_sel: bool) -> Line<'static> {
    Line::from(vec![
        prefix_span(is_sel),
        Span::styled(
            label.to_string(),
            Style::default()
                .fg(if is_sel { theme().accent } else { theme().text })
                .add_modifier(Modifier::BOLD),
        ),
    ])
}

fn state_color(state: &str) -> ratatui::style::Color {
    if state.starts_with("error:") {
        theme().err
    } else {
        theme().hint
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_errors_use_the_shared_error_color() {
        assert_eq!(state_color("error: connection refused"), theme().err);
        assert_eq!(state_color("ok"), theme().hint);
    }
}
