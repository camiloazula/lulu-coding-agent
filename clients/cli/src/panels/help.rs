//! `HelpPanel`: native command guide for slash commands and input affordances.

use std::sync::Arc;

use crate::config_writer::ConfigWriter;
use crate::runtime::terminal::Frame;
use agent::Config;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

use super::{
    handle_arrow_navigation, inset_panel_content, pad, prefix_span, render_table_list, split_panel,
    PanelAction, CLOSE_ESC, MOVE,
};
use crate::keymap::{Action, Binding, Key, Keymap};
use crate::theme::theme;

const BADGE_WIDTH: usize = 9;
const MIN_DESCRIPTION_WIDTH: usize = 16;
const MIN_LABEL_WIDTH: usize = 8;

#[derive(Debug, Clone)]
pub(crate) struct HelpCommand {
    pub(crate) name: String,
    pub(crate) desc: String,
    pub(crate) usage: String,
    pub(crate) aliases: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HelpSectionKind {
    Common,
    Configure,
    Capabilities,
    Web,
    Sessions,
    Skills,
    Input,
}

impl HelpSectionKind {
    const ALL: [Self; 7] = [
        Self::Common,
        Self::Configure,
        Self::Capabilities,
        Self::Web,
        Self::Sessions,
        Self::Skills,
        Self::Input,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Common => "Common",
            Self::Configure => "Configure",
            Self::Capabilities => "Capabilities",
            Self::Web => "Web",
            Self::Sessions => "Sessions",
            Self::Skills => "Skills",
            Self::Input => "Input",
        }
    }

    fn summary(self) -> &'static str {
        match self {
            Self::Common => "everyday conversation controls",
            Self::Configure => "runtime and project preferences",
            Self::Capabilities => "agent tools and integrations",
            Self::Web => "search provider setup",
            Self::Sessions => "saved threads and exit flow",
            Self::Skills => "project skills and custom verbs",
            Self::Input => "composer shortcuts",
        }
    }

    fn for_command(name: &str) -> Self {
        match name {
            "clear" | "compact" | "context" | "copy" | "help" | "status" => Self::Common,
            "logger" | "model" | "permissions" | "profile" | "telemetry" | "thinking" => {
                Self::Configure
            }
            "browser" | "capabilities" | "mcp" | "skills" => Self::Capabilities,
            "ddg" | "exa" | "tavily" => Self::Web,
            "exit" | "session" => Self::Sessions,
            _ => Self::Skills,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HelpRow {
    label: String,
    desc: String,
    badge: &'static str,
    command: Option<String>,
}

#[derive(Debug, Clone)]
struct HelpSection {
    kind: HelpSectionKind,
    rows: Vec<HelpRow>,
}

#[derive(Debug)]
pub(crate) struct HelpPanel {
    sections: Vec<HelpSection>,
    section_idx: usize,
    row_idx: usize,
}

impl HelpPanel {
    pub(crate) fn new(commands: Vec<HelpCommand>) -> Self {
        let mut sections: Vec<HelpSection> = HelpSectionKind::ALL
            .into_iter()
            .map(|kind| HelpSection {
                kind,
                rows: Vec::new(),
            })
            .collect();

        for command in commands {
            let kind = HelpSectionKind::for_command(&command.name);
            if let Some(section) = sections.iter_mut().find(|section| section.kind == kind) {
                let label = if command.usage.is_empty() {
                    format!("/{}", command.name)
                } else {
                    format!("/{} [{}]", command.name, command.usage)
                };
                let desc = if command.aliases.is_empty() {
                    command.desc
                } else {
                    let aliases = command
                        .aliases
                        .iter()
                        .map(|alias| format!("/{alias}"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!("{} · alias: {aliases}", command.desc)
                };
                section.rows.push(HelpRow {
                    label,
                    desc,
                    badge: badge_for_command(&command.name),
                    command: Some(format!("/{}", command.name)),
                });
            }
        }

        if let Some(input) = sections
            .iter_mut()
            .find(|section| section.kind == HelpSectionKind::Input)
        {
            input.rows.extend(input_rows());
        }

        sections.retain(|section| !section.rows.is_empty());
        Self {
            sections,
            section_idx: 0,
            row_idx: 0,
        }
    }

    pub(crate) fn render(
        &self,
        frame: &mut Frame,
        area: Rect,
        _cfg: &Config,
        _global_cfg: &Config,
    ) {
        let (body, footer) = split_panel(area);
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),
                Constraint::Length(2),
                Constraint::Min(1),
            ])
            .split(body);

        self.render_tabs(frame, chunks[0]);
        self.render_section_header(frame, chunks[1]);
        self.render_command_list(frame, chunks[2]);
        self.keymap().render_hint_row(frame, footer);
    }

    /// Sections switch with `←` `→` (and `tab`), so `esc` alone closes; the
    /// input section lists keys, not commands, so it has no rows to run.
    pub(crate) fn keymap(&self) -> Keymap {
        let section = Binding::new(
            &[Key::LEFT, Key::RIGHT, Key::TAB, Key::SHIFT_TAB],
            Action::Section,
        );
        if self.current_section_is_actionable() {
            Keymap::sheet(vec![
                MOVE,
                section,
                Binding::new(&[Key::ENTER], Action::Run),
                CLOSE_ESC,
            ])
        } else {
            Keymap::sheet(vec![section, CLOSE_ESC])
        }
    }

    pub(crate) fn handle_key(
        &mut self,
        key: KeyEvent,
        _cfg: &mut Arc<Config>,
        _global_cfg: &mut Arc<Config>,
        _writer: &ConfigWriter,
    ) -> PanelAction {
        let rows = self.current_rows_len();
        if self.current_section_is_actionable()
            && handle_arrow_navigation(key, &mut self.row_idx, rows)
        {
            return PanelAction::None;
        }
        match key.code {
            KeyCode::Tab | KeyCode::Right => {
                self.move_section(1);
                PanelAction::None
            }
            KeyCode::BackTab | KeyCode::Left => {
                self.move_section(-1);
                PanelAction::None
            }
            KeyCode::Enter => self
                .selected_command()
                .map_or(PanelAction::None, PanelAction::RunSlashCommand),
            _ => PanelAction::None,
        }
    }

    fn render_tabs(&self, frame: &mut Frame, area: Rect) {
        let content = inset_panel_content(area);
        frame.render_widget(
            Paragraph::new(self.tab_line(content.width as usize)),
            content,
        );
    }

    fn render_section_header(&self, frame: &mut Frame, area: Rect) {
        let section = self.current_section();
        let header = Paragraph::new(vec![
            Line::from(vec![
                Span::styled(
                    section.kind.title(),
                    Style::default()
                        .fg(theme().accent)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("  {}/{}", self.section_idx + 1, self.sections.len()),
                    Style::default().fg(theme().hint),
                ),
            ]),
            Line::from(Span::styled(
                section.kind.summary(),
                Style::default().fg(theme().hint),
            )),
        ]);
        frame.render_widget(header, inset_panel_content(area));
    }

    fn render_command_list(&self, frame: &mut Frame, area: Rect) {
        let section = self.current_section();
        let selected = self.row_idx.min(section.rows.len().saturating_sub(1));
        let label_width = help_label_width(&section.rows, area.width as usize);
        render_table_list(frame, area, section.rows.len(), selected, |i, is_sel| {
            render_help_row(
                &section.rows[i],
                is_sel && section.rows[i].command.is_some(),
                label_width,
            )
        });
    }

    fn tab_line(&self, width: usize) -> Line<'static> {
        let (start, end) = self.visible_tab_range(width);
        let mut spans = Vec::new();
        if start > 0 {
            // More tabs to the left: an ellipsis, never the focus glyph.
            spans.push(Span::styled("… ", Style::default().fg(theme().hint)));
        }
        for (index, section) in self.sections[start..end].iter().enumerate() {
            let absolute_index = start + index;
            let style = if absolute_index == self.section_idx {
                Style::default()
                    .fg(theme().accent)
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
            } else {
                Style::default().fg(theme().muted)
            };
            spans.push(Span::styled(
                format!(" {} ({}) ", section.kind.title(), section.rows.len()),
                style,
            ));
        }
        if end < self.sections.len() {
            spans.push(Span::styled(" …", Style::default().fg(theme().hint)));
        }
        crate::ui_text::fit_line_to_width(Line::from(spans), width)
    }

    fn visible_tab_range(&self, width: usize) -> (usize, usize) {
        let all_width = self.sections.iter().map(tab_width).sum::<usize>();
        if all_width <= width {
            return (0, self.sections.len());
        }

        let selected = self.section_idx.min(self.sections.len().saturating_sub(1));
        let budget = width.saturating_sub(4);
        let mut start = selected;
        let mut end = selected + 1;
        let mut used = tab_width(&self.sections[selected]);
        let mut prefer_left = true;

        loop {
            let left = start.checked_sub(1);
            let right = (end < self.sections.len()).then_some(end);
            let candidates = if prefer_left {
                [left, right]
            } else {
                [right, left]
            };
            let Some(next) = candidates
                .into_iter()
                .flatten()
                .find(|index| used + tab_width(&self.sections[*index]) <= budget)
            else {
                break;
            };
            used += tab_width(&self.sections[next]);
            if next < start {
                start = next;
            } else {
                end = next + 1;
            }
            prefer_left = !prefer_left;
        }
        (start, end)
    }

    fn current_section(&self) -> &HelpSection {
        &self.sections[self.section_idx.min(self.sections.len().saturating_sub(1))]
    }

    fn current_rows_len(&self) -> usize {
        self.current_section().rows.len()
    }

    fn current_section_is_actionable(&self) -> bool {
        self.current_section()
            .rows
            .iter()
            .any(|row| row.command.is_some())
    }

    fn selected_command(&self) -> Option<String> {
        self.current_section()
            .rows
            .get(self.row_idx)
            .and_then(|row| row.command.clone())
    }

    fn move_section(&mut self, delta: isize) {
        if self.sections.is_empty() {
            return;
        }
        let len = self.sections.len() as isize;
        let next = (self.section_idx as isize + delta).rem_euclid(len) as usize;
        self.section_idx = next;
        self.row_idx = self.row_idx.min(self.current_rows_len().saturating_sub(1));
    }
}

fn tab_width(section: &HelpSection) -> usize {
    crate::ui_text::display_width(section.kind.title()) + section.rows.len().to_string().len() + 4
}

fn help_label_width(rows: &[HelpRow], area_width: usize) -> usize {
    let desired = rows
        .iter()
        .map(|row| crate::ui_text::display_width(&row.label))
        .max()
        .unwrap_or(0)
        + 2;
    // Prefix + badge are structural. Once the terminal has enough room for a
    // useful command label and description, reserve description cells before
    // allowing a long dynamic skill verb or usage grammar to grow the column.
    let available = area_width.saturating_sub(2 + BADGE_WIDTH);
    let description_reserve = if available >= MIN_LABEL_WIDTH + MIN_DESCRIPTION_WIDTH {
        MIN_DESCRIPTION_WIDTH
    } else {
        0
    };
    desired.min(available.saturating_sub(description_reserve))
}

fn render_help_row(row: &HelpRow, is_sel: bool, label_width: usize) -> Line<'static> {
    let command_color = if is_sel { theme().accent } else { theme().text };
    let badge_color = if is_sel { theme().text } else { theme().muted };
    Line::from(vec![
        prefix_span(is_sel),
        Span::styled(
            pad(&row.label, label_width),
            Style::default()
                .fg(command_color)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            pad(row.badge, BADGE_WIDTH),
            Style::default().fg(badge_color),
        ),
        Span::styled(row.desc.clone(), Style::default().fg(theme().hint)),
    ])
}

fn badge_for_command(name: &str) -> &'static str {
    match name {
        "browser" | "capabilities" | "context" | "logger" | "mcp" | "model" | "permissions"
        | "profile" | "session" | "skills" | "telemetry" | "thinking" => "panel",
        "clear" | "compact" | "copy" | "exit" => "action",
        "ddg" | "exa" | "tavily" => "web",
        "help" | "status" => "info",
        _ => "skill",
    }
}

fn input_rows() -> Vec<HelpRow> {
    vec![
        HelpRow {
            label: "@path".to_string(),
            badge: "attach",
            desc: "inline a file or folder into the next turn".to_string(),
            command: None,
        },
        HelpRow {
            label: "!cmd".to_string(),
            badge: "shell",
            desc: "run a shell command directly".to_string(),
            command: None,
        },
        HelpRow {
            label: "tab".to_string(),
            badge: "complete",
            desc: "accept the selected slash-command suggestion".to_string(),
            command: None,
        },
        HelpRow {
            label: "shift+tab".to_string(),
            badge: "mode",
            desc: "cycle permission mode".to_string(),
            command: None,
        },
        HelpRow {
            label: "shift+enter".to_string(),
            badge: "newline",
            desc: "add a new line in the composer".to_string(),
            command: None,
        },
        HelpRow {
            label: "?".to_string(),
            badge: "keys",
            desc: "on an empty input, open this help".to_string(),
            command: None,
        },
        HelpRow {
            label: "ctrl+u".to_string(),
            badge: "clear",
            desc: "clear the input; esc never does".to_string(),
            command: None,
        },
        HelpRow {
            label: "esc".to_string(),
            badge: "back",
            desc: "close a sheet or list, deny a question, or stop a running turn".to_string(),
            command: None,
        },
        HelpRow {
            label: "ctrl+c".to_string(),
            badge: "cancel",
            desc: "stop a running turn; press twice on an empty input to exit".to_string(),
            command: None,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(name: &str) -> HelpCommand {
        HelpCommand {
            name: name.to_string(),
            desc: format!("{name} description"),
            usage: String::new(),
            aliases: Vec::new(),
        }
    }

    #[test]
    fn groups_known_commands_by_section() {
        let panel = HelpPanel::new(vec![
            command("status"),
            command("model"),
            command("browser"),
            command("exa"),
            command("session"),
            command("project-skill"),
        ]);

        let section_titles: Vec<_> = panel
            .sections
            .iter()
            .map(|section| section.kind.title())
            .collect();

        assert_eq!(
            section_titles,
            vec![
                "Common",
                "Configure",
                "Capabilities",
                "Web",
                "Sessions",
                "Skills",
                "Input"
            ]
        );
        assert_eq!(panel.sections[0].rows[0].label, "/status");
        assert_eq!(
            panel.sections[0].rows[0].command.as_deref(),
            Some("/status")
        );
        assert_eq!(panel.sections[5].rows[0].badge, "skill");
    }

    #[test]
    fn command_syntax_and_aliases_are_visible_without_duplicate_rows() {
        let panel = HelpPanel::new(vec![HelpCommand {
            name: "permissions".to_string(),
            desc: "Set permission mode".to_string(),
            usage: "default | bypass | cycle".to_string(),
            aliases: vec!["permit".to_string()],
        }]);

        let row = &panel.sections[0].rows[0];
        assert_eq!(row.label, "/permissions [default | bypass | cycle]");
        assert!(row.desc.contains("alias: /permit"));
        assert_eq!(panel.sections[0].rows.len(), 1);
        assert_eq!(row.command.as_deref(), Some("/permissions"));
    }

    #[test]
    fn narrow_tab_strip_always_contains_the_active_section() {
        let mut panel = HelpPanel::new(vec![
            command("status"),
            command("model"),
            command("browser"),
            command("exa"),
            command("session"),
            command("project-skill"),
        ]);

        for index in 0..panel.sections.len() {
            panel.section_idx = index;
            let (start, end) = panel.visible_tab_range(32);
            assert!((start..end).contains(&index));
            let text = panel
                .tab_line(32)
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>();
            assert!(text.contains(panel.current_section().kind.title()));
        }
    }

    #[test]
    fn long_skill_verbs_leave_room_for_badge_and_description() {
        let label = "/a-project-skill-with-a-long-descriptive-name";
        let row = HelpRow {
            label: label.to_string(),
            desc: "Run the project workflow".to_string(),
            badge: "skill",
            command: Some(label.to_string()),
        };

        let rows = vec![row];
        let width = 56;
        let label_width = help_label_width(&rows, width);
        let line =
            crate::ui_text::fit_line_to_width(render_help_row(&rows[0], true, label_width), width);
        let text = line
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect::<String>();

        assert!(label_width < crate::ui_text::display_width(label));
        assert!(text.contains("skill"));
        assert!(text.contains("Run the"));
        assert!(crate::ui_text::line_width(&line) <= width);
    }

    #[test]
    fn input_reference_rows_are_non_actionable() {
        let mut panel = HelpPanel::new(vec![command("status")]);
        panel.section_idx = panel.sections.len() - 1;
        let mut cfg = Arc::new(Config::default());
        let mut global_cfg = Arc::new(Config::default());
        let writer = ConfigWriter::test_sink();

        assert!(!panel.current_section_is_actionable());
        assert!(matches!(
            panel.handle_key(
                KeyEvent::from(KeyCode::Enter),
                &mut cfg,
                &mut global_cfg,
                &writer,
            ),
            PanelAction::None
        ));
        assert_eq!(panel.row_idx, 0);
    }

    #[test]
    fn tab_cycles_sections_and_clamps_selected_row() {
        let mut panel = HelpPanel::new(vec![command("status"), command("model")]);
        panel.row_idx = 4;
        let mut cfg = Arc::new(Config::default());
        let mut global_cfg = Arc::new(Config::default());
        let writer = ConfigWriter::test_sink();

        panel.handle_key(
            KeyEvent::from(KeyCode::Tab),
            &mut cfg,
            &mut global_cfg,
            &writer,
        );

        assert_eq!(panel.current_section().kind, HelpSectionKind::Configure);
        assert_eq!(panel.row_idx, 0);

        panel.handle_key(
            KeyEvent::from(KeyCode::BackTab),
            &mut cfg,
            &mut global_cfg,
            &writer,
        );

        assert_eq!(panel.current_section().kind, HelpSectionKind::Common);
    }

    #[test]
    fn left_arrow_moves_section_inside_active_help_panel() {
        let mut panel = crate::panels::ActivePanel::Help(HelpPanel::new(vec![
            command("status"),
            command("model"),
        ]));
        let mut cfg = Arc::new(Config::default());
        let mut global_cfg = Arc::new(Config::default());
        let writer = ConfigWriter::test_sink();

        let action = panel.handle_key(
            KeyEvent::from(KeyCode::Tab),
            &mut cfg,
            &mut global_cfg,
            &writer,
        );
        assert!(matches!(action, PanelAction::None));
        let action = panel.handle_key(
            KeyEvent::from(KeyCode::Left),
            &mut cfg,
            &mut global_cfg,
            &writer,
        );

        assert!(matches!(action, PanelAction::None));
        let crate::panels::ActivePanel::Help(help) = panel else {
            panic!("help panel should remain open");
        };
        assert_eq!(help.current_section().kind, HelpSectionKind::Common);
    }

    #[test]
    fn enter_runs_selected_slash_command() {
        let mut panel = HelpPanel::new(vec![command("status")]);
        let mut cfg = Arc::new(Config::default());
        let mut global_cfg = Arc::new(Config::default());
        let writer = ConfigWriter::test_sink();

        let action = panel.handle_key(
            KeyEvent::from(KeyCode::Enter),
            &mut cfg,
            &mut global_cfg,
            &writer,
        );

        assert!(matches!(
            action,
            PanelAction::RunSlashCommand(command) if command == "/status"
        ));
    }
}
