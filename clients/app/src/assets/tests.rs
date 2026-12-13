//! The asset source: the extra and the default icons resolve, and the mark's layers.

use super::*;

#[test]
fn the_extra_and_the_default_icons_resolve() {
    for path in [
        "icons/shield.svg",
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

#[test]
fn the_marks_layers_resolve_and_share_one_view_box() {
    for path in [MARK_OUTLINE, MARK_BODY, MARK_EYES] {
        let svg = AppAssets.load(path).unwrap().expect(path);
        let svg = std::str::from_utf8(&svg).unwrap();
        assert!(svg.starts_with("<svg"), "{path}");
        assert!(svg.contains("viewBox=\"-10 -10 560 440\""), "{path}");
        assert!(AppAssets
            .list("brand/")
            .unwrap()
            .iter()
            .any(|listed| listed.as_ref() == path));
    }
}
