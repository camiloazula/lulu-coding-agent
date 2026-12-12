//! Tests of submitting the input: a message, a command, a shell line, and what a busy turn does.

use std::{path::Path, sync::Arc, time::Duration};

use tokio::sync::mpsc;

use super::*;
use crate::panels::ActivePanel;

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

/// A run of `command` in `folder`, as the run loop starts it.
fn started(
    runs: &mut agent::shell::Runs,
    command: String,
    folder: &Path,
    timeout: Duration,
) -> impl Future<Output = Option<Ended>> + Send + 'static {
    runs.start(command, folder.to_path_buf(), timeout)
}

mod pastes;
mod routes;
