//! The one-shot run's tests: its answer, its stderr, its turns and its events.

use super::*;
use crate::registration;
use agent::{AgentErrorSource, AgentEvent};
use tokio::sync::mpsc;

mod answer;
mod events;
mod stderr;
mod turns;
