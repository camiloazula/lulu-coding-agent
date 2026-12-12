//! The binary's tests by topic: command line, start-up, shutdown, languages, one-shot.

use super::*;
use agent::{AgentErrorSource, AgentEvent};
use tokio::sync::mpsc;

mod args;
mod languages;
mod one_shot;
mod shutdown;
mod startup;
