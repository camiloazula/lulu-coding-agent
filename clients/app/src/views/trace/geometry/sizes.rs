//! The parts of the trace's sizes ([`super::TraceMetrics`]) that go
//! together: a turn's block at Far and its lanes, a frame's room and the
//! rows in it, and the chrome over the plane.

/// A turn's block at Far: every one is the same size, its lanes against
/// its own clock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FarSizes {
    /// The block, across and down.
    pub width: f32,
    pub height: f32,
    /// A lane at Far: its row, its label's room, its track's thickness.
    pub lane_h: f32,
    pub lane_gap: f32,
    pub lane_label_w: f32,
    pub track_h: f32,
}

/// A frame's room and the rows in it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameSizes {
    /// The room between two rows, which an edge curves through.
    pub row_gap: f32,
    /// Between two cards side by side, and before a row's asides.
    pub col_gap: f32,
    /// A frame's room around its cards, at its sides and its foot.
    pub pad: f32,
    /// A frame's room over its first row, where its title is.
    pub top: f32,
    /// Between two frames.
    pub gap: f32,
    /// The quiet row that says what a saved turn keeps: as wide as four
    /// cards at Near, at every step.
    pub notice_w: f32,
    pub notice_h: f32,
}

/// The chrome over the plane and beside it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChromeSizes {
    /// The room the turn rail keeps at the plane's right edge, across
    /// (`views::rail`), when it is drawn.
    pub rail_w: f32,
    /// A control over the plane (the zoom's, Fit, Follow), high.
    pub control_h: f32,
    /// The caption a node shows beside it, across: nineteen of the chrome's
    /// letters, its title wrapped in it.
    pub caption_w: f32,
    /// The row of controls at the plane's top right, `Fit turn` and the zoom
    /// control side by side, across (thirteen of the chrome's letters):
    /// what the `Search nodes` field leaves free.
    pub controls_w: f32,
    /// The least the `Search nodes` field is narrowed to when the plane is
    /// too narrow for it and the controls in one row.
    pub find_least_w: f32,
}
