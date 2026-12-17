//! Tests of the key actions: what each action does to the app and the agent.

use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::panels::{ActivePanel, EffortSheet, PermissionsSheet};
use crate::turn::TurnBlock;
use capability_permission::PermissionConfigExt;
use tokio::sync::mpsc;

fn app() -> App {
    App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    )
}

mod actions;
mod providers;
mod settings;
