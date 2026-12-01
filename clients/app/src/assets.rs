//! The asset source: gpui-kit's default icons and the few Lucide icons the
//! app adds (`app.md` §5), all ISC-licensed and embedded by gpui-kit.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

gpui_kit::assets::icon_assets!(
    pub ExtraIcons,
    [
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

/// The app's asset source: the extra icons, then gpui-kit's.
#[derive(Debug, Clone, Copy, Default)]
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_extra_and_the_default_icons_resolve() {
        for path in [
            "icons/shield-check.svg",
            "icons/shield-off.svg",
            "icons/zap.svg",
            "icons/square.svg",
            "icons/arrow-up.svg",
            "icons/circle-check.svg",
            "icons/loader-circle.svg",
            "icons/circle-x.svg",
            "icons/info.svg",
            "icons/pencil.svg",
            "icons/x.svg",
            "icons/rotate-ccw.svg",
            "icons/circle-pause.svg",
            "icons/play.svg",
            "icons/arrow-right.svg",
            "icons/sparkles.svg",
            "icons/corner-down-right.svg",
            "icons/trash.svg",
            "icons/git-branch.svg",
            "icons/folder.svg",
            "icons/folder-open.svg",
            "icons/ellipsis.svg",
            "icons/panel-right.svg",
            "icons/maximize-2.svg",
            "icons/minimize-2.svg",
            "icons/archive.svg",
            "icons/archive-restore.svg",
            "icons/arrow-left.svg",
            "icons/sliders-horizontal.svg",
            "icons/reply.svg",
            "icons/sliders-vertical.svg",
            "icons/circle-dashed.svg",
            "icons/calendar.svg",
            "icons/check.svg",
            "icons/server.svg",
            "icons/cpu.svg",
            "icons/gauge.svg",
            "icons/chart-pie.svg",
            "icons/lock.svg",
            "icons/file-sliders.svg",
            "icons/user-round.svg",
            "icons/blocks.svg",
            "icons/plug.svg",
            "icons/globe.svg",
            "icons/bell.svg",
            "icons/palette.svg",
            "icons/logs.svg",
            "icons/keyboard.svg",
            "icons/square-slash.svg",
            "icons/wrench.svg",
            "icons/book-open.svg",
            "icons/settings.svg",
            "icons/folder-plus.svg",
            "icons/badge-question-mark.svg",
            "icons/circle-chevron-left.svg",
            "icons/circle-chevron-right.svg",
            "icons/git-commit-horizontal.svg",
            "icons/download.svg",
            "icons/brain.svg",
            "icons/paperclip.svg",
            "icons/message-circle.svg",
            "icons/text-search.svg",
            "icons/file-pen-line.svg",
            "icons/layers.svg",
            "icons/webhook.svg",
            "icons/fold-vertical.svg",
            "icons/messages-square.svg",
            "icons/workflow.svg",
            "icons/text-align-start.svg",
            "icons/file-text.svg",
            "icons/square-terminal.svg",
        ] {
            let svg = AppAssets.load(path).unwrap();
            assert!(svg.is_some_and(|svg| svg.starts_with(b"<svg")), "{path}");
        }
        assert!(!matches!(AppAssets.load("icons/nope.svg"), Ok(Some(_))));
    }
}
