//! Color palette for ratatui rendering.

use ratatui::style::Color;

pub(crate) const PRIMARY: Color = Color::Rgb(255, 92, 0);
pub(crate) const SECONDARY: Color = Color::Rgb(255, 158, 94);
/// Muted supporting text. This neutral midpoint stays above a 4.5:1 contrast
/// ratio against both black and white terminal backgrounds.
pub(crate) const DIM_COLOR: Color = Color::Rgb(117, 117, 117);
pub(crate) const THIRD: Color = Color::Rgb(110, 116, 143);
/// Diff + additions · `✓` done tool status · git-clean marker. Single source
/// of truth: `diff_render`, `turn::render`, and the banner strip all read this.
pub(crate) const ADD_COLOR: Color = Color::Rgb(120, 200, 120);
/// Errors and destructive diff rows. Shared so failures never depend on the
/// host terminal's ANSI-red definition.
pub(crate) const ERROR_COLOR: Color = Color::Rgb(220, 95, 95);
