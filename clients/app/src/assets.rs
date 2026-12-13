//! The asset source: gpui-kit's default icons and the few Lucide icons the
//! app adds (`app.md` §5), all ISC-licensed and embedded by gpui-kit, and the
//! three layers of the mark (`app.md` §4), the app's own drawings.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

gpui_kit::assets::icon_assets!(
    pub ExtraIcons,
    [
        Shield,
        ShieldCheck,
        ShieldOff,
        Zap,
        Square,
        CircleQuestionMark,
        CornerDownRight,
        Sparkles,
        Pencil,
        X,
        RotateCcw,
        CirclePause,
        Play,
        ArrowRight,
        Trash,
        Folder,
        FolderOpen,
        GitBranch,
        Pin,
        PinOff,
        Archive,
        ArchiveRestore,
        ArrowLeft,
        SlidersHorizontal,
        Calendar,
        Check,
        Server,
        Cpu,
        Gauge,
        ChartPie,
        Lock,
        UserRound,
        Blocks,
        Plug,
        Globe,
        Bell,
        Palette,
        Logs,
        Keyboard,
        SquareSlash,
        Wrench,
        BookOpen,
        Settings,
        FolderPlus,
        BadgeQuestionMark,
        ScrollText,
        Puzzle,
        CircleChevronLeft,
        CircleChevronRight,
        GitCommitHorizontal,
        Download,
        Maximize2,
        Minimize2,
        Brain,
        Paperclip,
        MessageCircle,
        TextSearch,
        FilePenLine,
        Layers,
        Webhook,
        FoldVertical,
        MessagesSquare,
        Workflow,
        TextAlignStart,
        FileSliders,
        Reply,
        SlidersVertical,
        CircleDashed,
    ]
);

/// The mark's outline layer (`views::brand`): the soma and the limbs, wide.
pub const MARK_OUTLINE: &str = "brand/mark-outline.svg";
/// The mark's body layer: the soma and the limbs, narrower, over the outline.
pub const MARK_BODY: &str = "brand/mark-body.svg";
/// The mark's eyes layer: the two pills.
pub const MARK_EYES: &str = "brand/mark-eyes.svg";

/// The app's asset source: the extra icons, the mark's layers, then
/// gpui-kit's.
#[derive(Debug, Clone, Copy, Default)]
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        let layer: Option<&'static [u8]> = match path {
            MARK_OUTLINE => Some(include_bytes!("../assets/brand/mark-outline.svg")),
            MARK_BODY => Some(include_bytes!("../assets/brand/mark-body.svg")),
            MARK_EYES => Some(include_bytes!("../assets/brand/mark-eyes.svg")),
            _ => None,
        };
        if let Some(bytes) = layer {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        paths.extend(
            [MARK_OUTLINE, MARK_BODY, MARK_EYES]
                .into_iter()
                .filter(|layer| layer.starts_with(path))
                .map(SharedString::from),
        );
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

#[cfg(test)]
mod tests;
