//! The words and the changes of the logs page (design spec §9.12), with
//! the telemetry rows under it. A row is a [`FieldId`] (what an event names
//! it by, and its label), its detail lines and notes are constants here,
//! and a change is a function that saves it and applies it at once, so the
//! terminal's sheet and the app's window say and do the same.

pub mod logs;

/// A field a page declares once: its id and its label together, so no table
/// of labels runs beside the ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldId {
    /// What the page knows the field by; events name it.
    pub id: &'static str,
    pub label: &'static str,
}
