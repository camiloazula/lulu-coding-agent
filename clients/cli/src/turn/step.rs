//! What a tool call is as a step (design spec §9.6) as the terminal draws it:
//! its label's target cut to the width. What a step is beyond its words (its
//! [`Verb`], the meta and the rows a failure adds, which steps fold) is the
//! SDK's (`agent::turn::steps`); the renderer in `render/tool.rs` lays them
//! out.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use agent::capabilities_core::ToolIdentity;
use agent::model::tool_display::WORKSPACE;
use agent::{LabelTarget, ToolLabel};

use crate::format;
use crate::tui::WidthTier;

pub(crate) use agent::turn::steps::{meta, output, Verb, LOCAL_RUN};

/// What the step acted on, cut to `width` cells: its label's target (§9.6),
/// a path shortened from the left (§8; below the full tier, to its folder
/// and name at most, §7).
pub(crate) fn target(label: &ToolLabel, width: usize, tier: WidthTier) -> String {
    match &label.target {
        LabelTarget::None => String::new(),
        LabelTarget::Path(path) => step_path(path, width, tier),
        LabelTarget::Text(text) => crate::ui_text::truncate_to_width(text, width),
    }
}

/// The root every step row and the question card shorten paths against: the
/// workspace the TUI scans (`app.composer.fp_root`), installed once at start
/// by [`set_workspace_root`]; else the working directory, read once.
static WORKSPACE_ROOT: OnceLock<PathBuf> = OnceLock::new();

/// Install the workspace root, once, before the first frame. A later call
/// changes nothing.
pub(crate) fn set_workspace_root(root: &Path) {
    if WORKSPACE_ROOT.set(root.to_path_buf()).is_err() {
        tracing::warn!(root = %root.display(), "the workspace root was already set; keeping the first");
    }
}

/// See [`WORKSPACE_ROOT`]: read once, never per render.
pub(crate) fn workspace_root() -> &'static Path {
    WORKSPACE_ROOT.get_or_init(|| std::env::current_dir().unwrap_or_default())
}

/// A step's path in `width` cells, relative to the workspace: whole on a
/// full-width row, at most its folder and name on a narrower one (§7). The
/// workspace itself reads `workspace`.
pub(crate) fn step_path(path: &str, width: usize, tier: WidthTier) -> String {
    let root = workspace_root();
    if Path::new(path) == root {
        return crate::ui_text::truncate_to_width(WORKSPACE, width);
    }
    if tier == WidthTier::Full {
        format::path(path, Some(root), width)
    } else {
        format::short_path(path, Some(root), width)
    }
}

/// The label of the user's own `!command` row: `Run` and the command.
pub(crate) fn local_run_label(command: &str) -> ToolLabel {
    ToolLabel {
        verb: ToolIdentity::Bash.display().verb.into_owned(),
        target: command
            .lines()
            .next()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map_or(LabelTarget::None, |line| {
                LabelTarget::Text(line.to_string())
            }),
    }
}

#[cfg(test)]
mod tests;
