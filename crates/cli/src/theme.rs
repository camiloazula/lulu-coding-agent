//! Color palette for ratatui rendering.

use ratatui::style::Color;

pub(crate) const PRIMARY: Color = Color::Rgb(255, 92, 0);
pub(crate) const SECONDARY: Color = Color::Rgb(255, 158, 94);
pub(crate) const DIM_COLOR: Color = Color::Rgb(78, 78, 78);
pub(crate) const THIRD: Color = Color::Rgb(109, 115, 142);
/// Diff + additions · `✓` done tool status · git-clean marker. Single source
/// of truth: `diff_render`, `turn::render`, and the banner strip all read this.
pub(crate) const ADD_COLOR: Color = Color::Rgb(120, 200, 120);
