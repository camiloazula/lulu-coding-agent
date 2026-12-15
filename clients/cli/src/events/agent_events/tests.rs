//! Tests of the agent's events: what each one does to the app, the transcript and the turn.

use super::*;
use crate::turn::{ToolStatus, TurnBlock};
use agent::AgentErrorSource;
use std::sync::Arc;

fn test_app() -> App {
    App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        Vec::new(),
    )
}

fn text_delta(data: &str) -> AgentEvent {
    AgentEvent::TextDelta {
        data: data.to_string(),
    }
}

fn draft_rejected() -> AgentEvent {
    AgentEvent::DraftRejected {
        capability: "grounding".to_string(),
        reason: "unsupported claim\nquote the search".to_string(),
        draft_solid_bytes: None,
    }
}

/// The rows `block` prints, as text.
fn rendered(block: &TurnBlock) -> Vec<String> {
    crate::turn::render::block_to_lines(block, 100)
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect()
        })
        .collect()
}

// ── assistant text streams live (design spec §9.8) ──

fn row_texts(lines: &[ratatui::text::Line<'_>]) -> Vec<String> {
    lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect()
}

/// What the live area draws above the live line.
fn live(app: &App) -> Vec<String> {
    row_texts(&crate::tui::active_rows::active_lines(app, 80))
}

/// What one run-loop flush prints into scrollback.
fn flush(app: &mut App) -> Vec<String> {
    let lines = crate::scrollback::pending_lines(app, 80);
    row_texts(&crate::scrollback::wrap_rows(lines, 80))
}

mod live;
mod turn_state;
