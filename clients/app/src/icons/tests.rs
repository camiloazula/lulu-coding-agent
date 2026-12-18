//! The icons' tests: each glyph and kind, the buttons and meters, the assets, the scan.
use std::path::Path;

use agent::turn::trace::{NodeKind, TurnStatus};

use super::*;
use crate::source_scan::{is_test_file, rust_files};

/// `app.md` §5's table: the shape and the role of each meaning, by
/// identity (`ModeBypass` and `Err` share a value and are two roles).
#[test]
fn each_glyph_is_the_icon_and_role_section_5_names() {
    for (glyph, name, role) in [
        (Glyph::Done, IconName::CircleCheck, Role::Ok),
        (Glyph::Failed, IconName::CircleX, Role::Err),
        (Glyph::Faulty, IconName::CircleAlert, Role::Err),
        (Glyph::Waiting, IconName::CircleQuestionMark, Role::Warn),
        (Glyph::StoppedByYou, IconName::CirclePause, Role::Hint),
        (Glyph::StoppedEarly, IconName::TriangleAlert, Role::Warn),
        (Glyph::Reasoning, IconName::Sparkles, Role::Hint),
        (Glyph::Retried, IconName::RotateCcw, Role::Hint),
        (Glyph::Notice, IconName::Info, Role::Muted),
        (Glyph::Running, IconName::LoaderCircle, Role::Accent),
        (Glyph::Queued, IconName::CornerDownRight, Role::Hint),
        (Glyph::Folded, IconName::ChevronRight, Role::Hint),
        (Glyph::Unfolded, IconName::ChevronDown, Role::Hint),
        (
            Glyph::Mode(Mode::Manual),
            IconName::ShieldCheck,
            Role::ModeManual,
        ),
        (Glyph::Mode(Mode::Auto), IconName::Zap, Role::ModeAuto),
        (
            Glyph::Mode(Mode::Bypass),
            IconName::ShieldOff,
            Role::ModeBypass,
        ),
    ] {
        assert_eq!(glyph.shape().path(), name.path(), "{glyph:?}");
        assert_eq!(glyph.role(), role, "{glyph:?}");
        for tokens in [Tokens::dark(), Tokens::light()] {
            assert_eq!(
                glyph.paint(&tokens),
                tokens.of(role),
                "{glyph:?} is painted by role"
            );
        }
    }
}

/// §5: the git icon is the branch shape in `hint`, `warn` or `ahead`.
#[test]
fn the_git_icon_is_painted_by_where_the_folder_stands() {
    for (standing, role) in [
        (WorktreeStanding::Clean, Role::Hint),
        (WorktreeStanding::Dirty, Role::Warn),
        (WorktreeStanding::Ahead, Role::Ahead),
    ] {
        assert_eq!(git_role(standing), role, "{standing:?}");
    }
    assert_eq!(Chrome::Branch.shape().path(), IconName::GitBranch.path());
}

/// One shape, one meaning: no two glyphs share a shape, and a control's
/// or a section's icon is never another's, except that closing,
/// dismissing and removing are all the one cross. The right chevron is
/// the fold's in a list and Forward's in the window's title row.
#[test]
fn one_shape_carries_one_meaning() {
    let mut seen: Vec<(String, String)> = Vec::new();
    for glyph in Glyph::ALL {
        seen.push((glyph.shape().path().to_string(), format!("{glyph:?}")));
    }
    for chrome in Chrome::ALL {
        seen.push((chrome.shape().path().to_string(), format!("{chrome:?}")));
    }
    for page in PageIcon::ALL {
        seen.push((page.shape().path().to_string(), format!("{page:?}")));
    }
    // A kind takes its owner's shape, the same meaning, and has none of
    // its own then; a kind with no owner has a shape nobody else has.
    for kind in TraceNodeKind::ALL {
        match kind.owner() {
            Some(Owner::Glyph(glyph)) => {
                assert_eq!(kind.shape().path(), glyph.shape().path(), "{kind:?}");
            }
            Some(Owner::Page(page)) => {
                assert_eq!(kind.shape().path(), page.shape().path(), "{kind:?}");
            }
            None => seen.push((kind.shape().path().to_string(), format!("Kind::{kind:?}"))),
        }
    }
    for (at, (path, who)) in seen.iter().enumerate() {
        for (other_path, other) in &seen[at + 1..] {
            let crosses = ["ClosePane", "Dismiss", "Remove"];
            let both_crosses = crosses.contains(&who.as_str()) && crosses.contains(&other.as_str());
            let chevrons = ["Folded", "HistoryForward"];
            let both_chevrons =
                chevrons.contains(&who.as_str()) && chevrons.contains(&other.as_str());
            assert!(
                path != other_path || both_crosses || both_chevrons,
                "{who} and {other} are both {path}"
            );
        }
    }
}

/// The Trace view's kinds (`app.md` §5): the shape and the role of each,
/// by identity, and the colour its tile takes.
#[test]
fn each_kind_is_the_icon_and_role_section_5_names() {
    for (kind, name, role) in [
        (TraceNodeKind::You, IconName::MessageCircle, Role::Text),
        (
            TraceNodeKind::Prompt,
            IconName::FileSliders,
            Role::ChipPaste,
        ),
        (TraceNodeKind::Request, IconName::Cpu, Role::Ahead),
        (TraceNodeKind::Thinking, IconName::Sparkles, Role::Ahead),
        (TraceNodeKind::Text, IconName::TextAlignStart, Role::Accent),
        (TraceNodeKind::Draft, IconName::RotateCcw, Role::Hint),
        (TraceNodeKind::Read, IconName::FileText, Role::TagPath),
        (TraceNodeKind::Search, IconName::TextSearch, Role::TagPath),
        (TraceNodeKind::Write, IconName::FilePenLine, Role::TagPath),
        (TraceNodeKind::Run, IconName::SquareTerminal, Role::TagPath),
        (TraceNodeKind::Web, IconName::Globe, Role::TagPath),
        (TraceNodeKind::Mcp, IconName::Plug, Role::TagPath),
        (TraceNodeKind::Skill, IconName::ScrollText, Role::TagPath),
        (TraceNodeKind::Tool, IconName::Wrench, Role::TagPath),
        (TraceNodeKind::Fold, IconName::Layers, Role::TagPath),
        (
            TraceNodeKind::Waiting,
            IconName::CircleQuestionMark,
            Role::Warn,
        ),
        (TraceNodeKind::Hook, IconName::Webhook, Role::Hint),
        (TraceNodeKind::Nudge, IconName::Reply, Role::Accent),
        (
            TraceNodeKind::Setting,
            IconName::SlidersVertical,
            Role::ChipPaste,
        ),
        (
            TraceNodeKind::Context,
            IconName::FoldVertical,
            Role::ChipPaste,
        ),
        (TraceNodeKind::Unplaced, IconName::CircleDashed, Role::Hint),
        (TraceNodeKind::Done, IconName::CircleCheck, Role::Ok),
        (TraceNodeKind::Failed, IconName::CircleX, Role::Err),
        (TraceNodeKind::Stopped, IconName::CirclePause, Role::Hint),
        (
            TraceNodeKind::StoppedEarly,
            IconName::TriangleAlert,
            Role::Warn,
        ),
    ] {
        assert_eq!(kind.shape().path(), name.path(), "{kind:?}");
        assert_eq!(kind.role(), role, "{kind:?}");
        for tokens in [Tokens::dark(), Tokens::light()] {
            assert_eq!(kind.paint(&tokens), tokens.of(role), "{kind:?}");
            let tile = if kind == TraceNodeKind::You {
                tokens.raised
            } else {
                tokens.tile_fill(tokens.of(role))
            };
            assert_eq!(kind.tile(&tokens), tile, "{kind:?}");
        }
    }
}

/// A call's kind comes from what ran it, never from its tool's name: a
/// tool with no identity is an MCP server's.
#[test]
fn a_calls_kind_is_its_tools_identity() {
    use agent::capabilities_core::ToolIdentity as Id;
    use agent::present::StepSource;
    let call = |family| {
        NodeKind::Tool(agent::turn::trace::ToolFacts {
            call: agent::turn::trace::CallRef::new(0, "c"),
            family,
            label: agent::model::ToolLabel {
                verb: "Do".to_string(),
                target: agent::model::LabelTarget::None,
            },
            size: String::new(),
            waited_ms: 0,
            rewrite: None,
            held: None,
            yours: false,
        })
    };
    for (family, kind) in [
        (StepSource::Call(Some(Id::Read)), TraceNodeKind::Read),
        (
            StepSource::Call(Some(Id::TextSearch)),
            TraceNodeKind::Search,
        ),
        (StepSource::Call(Some(Id::AstSearch)), TraceNodeKind::Search),
        (StepSource::Call(Some(Id::Edit)), TraceNodeKind::Write),
        (StepSource::Call(Some(Id::Write)), TraceNodeKind::Write),
        (StepSource::Call(Some(Id::Bash)), TraceNodeKind::Run),
        (StepSource::Shell, TraceNodeKind::Run),
        (StepSource::Call(Some(Id::WebSearch)), TraceNodeKind::Web),
        (StepSource::Call(Some(Id::WebFetch)), TraceNodeKind::Web),
        (StepSource::Call(Some(Id::UseSkill)), TraceNodeKind::Skill),
        (StepSource::Call(Some(Id::RepoMap)), TraceNodeKind::Tool),
        (StepSource::Call(None), TraceNodeKind::Mcp),
    ] {
        assert_eq!(TraceNodeKind::of(&call(family)), kind, "{family:?}");
    }
    assert_eq!(
        TraceNodeKind::of(&NodeKind::End(TurnStatus::Cancelled)),
        TraceNodeKind::Stopped
    );
    assert_eq!(
        TraceNodeKind::of(&NodeKind::Fold { calls: Vec::new() }),
        TraceNodeKind::Fold
    );
}

/// Every section of both sheets has an icon, in the sheets' order.
#[test]
fn every_section_of_both_sheets_has_an_icon() {
    let sections: Vec<PageIcon> = nav_sections::NavSection::ALL
        .into_iter()
        .map(PageIcon::Settings)
        .chain(
            help_sections::HelpSection::ALL
                .into_iter()
                .map(PageIcon::Help),
        )
        .collect();
    assert_eq!(sections, PageIcon::ALL);
}

#[test]
fn the_send_button_is_an_arrow_a_square_or_grey() {
    assert_eq!(
        send_look(SendButton {
            running: false,
            waiting: false,
        }),
        (Chrome::Send, Role::Accent, "Send")
    );
    assert_eq!(
        send_look(SendButton {
            running: true,
            waiting: false,
        }),
        (Chrome::Stop, Role::Accent, "Stop")
    );
    assert_eq!(
        send_look(SendButton {
            running: true,
            waiting: true,
        }),
        (Chrome::Stop, Role::Hint, "Stop")
    );
    assert_eq!(
        send_look(SendButton {
            running: false,
            waiting: true,
        }),
        (Chrome::Send, Role::Hint, "Send"),
        "a question with no turn (the pane's own run) is grey too"
    );
}

#[test]
fn the_meter_is_accent_and_warn_past_the_mark() {
    assert_eq!(meter_role(false), Role::Accent);
    assert_eq!(meter_role(true), Role::Warn);
    assert!(
        (RING - SIZE).abs() < f32::EPSILON,
        "the ring is an icon's size"
    );
}

/// The ring fills from twelve o'clock, clockwise: a quarter ends at three
/// o'clock, a half at six; nothing draws no arc, and too much is a turn.
#[test]
fn the_ring_fills_from_the_top_clockwise() {
    let centre = point(px(10.), px(10.));
    let near = |spot: Point<Pixels>, x: f32, y: f32| {
        (spot.x.as_f32() - x).abs() < 0.01 && (spot.y.as_f32() - y).abs() < 0.01
    };
    let quarter = ring_arc(0.25, centre, 6.);
    assert!(near(quarter[0], 10., 4.), "it starts at the top");
    assert!(
        near(*quarter.last().unwrap(), 16., 10.),
        "a quarter ends on the right"
    );
    let half = ring_arc(0.5, centre, 6.);
    assert!(
        near(*half.last().unwrap(), 10., 16.),
        "a half ends at the bottom"
    );
    assert!(ring_arc(0., centre, 6.).is_empty());
    assert_eq!(ring_arc(1.5, centre, 6.), ring_arc(1., centre, 6.));
}

/// The icons the app can draw all resolve in the asset source.
#[test]
fn every_icon_resolves_in_the_assets() {
    use gpui_kit::AssetSource as _;
    let mut names: Vec<IconName> = Glyph::ALL.iter().map(|glyph| glyph.shape()).collect();
    names.extend(Chrome::ALL.iter().map(|chrome| chrome.shape()));
    names.extend(PageIcon::ALL.iter().map(|page| page.shape()));
    names.extend(TraceNodeKind::ALL.iter().map(|kind| kind.shape()));
    names.push(IconName::Check);
    for name in names {
        let path = name.path();
        let svg = crate::assets::AppAssets.load(&path).unwrap();
        assert!(svg.is_some_and(|svg| svg.starts_with(b"<svg")), "{path}");
    }
}

/// Whether a line of code names an icon: the enum of gpui-kit's, or the
/// path of one of its SVGs.
fn names_an_icon(code: &str) -> bool {
    code.contains("IconName") || code.contains("icons/")
}

#[test]
fn the_icon_scan_sees_each_way_to_name_one() {
    for planted in [
        "Icon::new(IconName::CircleCheck)",
        "use gpui_kit::assets::IconName;",
        "let icon = gpui_kit::assets::IconName::Square;",
        "Icon::empty().path(\"icons/circle-check.svg\")",
    ] {
        assert!(names_an_icon(planted), "{planted}");
    }
    for fine in [
        "icons::Glyph::Done.icon(&t)",
        "Chrome::Edit.icon()",
        "let icons = 3;",
    ] {
        assert!(!names_an_icon(fine), "{fine}");
    }
}

/// Whether `path` may name an icon: the icons module (`src/icons.rs` and
/// what sits in `src/icons/`), the asset list (`src/assets.rs`), or a
/// test file.
fn may_name_an_icon(src: &Path, path: &Path) -> bool {
    path == src.join("icons.rs")
        || path.starts_with(src.join("icons"))
        || path == src.join("assets.rs")
        || is_test_file(path.strip_prefix(src).unwrap())
}

#[test]
fn the_icon_scan_exempts_the_icons_module_and_test_files_only() {
    let src = Path::new("/app/src");
    for exempt in [
        "/app/src/icons.rs",
        "/app/src/icons/tests.rs",
        "/app/src/assets.rs",
        "/app/src/views/tests.rs",
        "/app/src/views/rail/tests.rs",
        "/app/src/views/rail_tests/rows.rs",
    ] {
        assert!(may_name_an_icon(src, Path::new(exempt)), "{exempt}");
    }
    for scanned in ["/app/src/views/rail.rs", "/app/src/icons_extra.rs"] {
        assert!(!may_name_an_icon(src, Path::new(scanned)), "{scanned}");
    }
}

/// `app.md` §5: a status icon comes from this module, never from a
/// literal elsewhere. The asset list (`assets.rs`) is the other file that
/// has to name them, to embed them.
#[test]
fn no_other_module_names_an_icon() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    assert!(files.len() > 5, "{files:?}");
    let mut offenders = Vec::new();
    for path in files.iter().filter(|path| !may_name_an_icon(&src, path)) {
        let source = std::fs::read_to_string(path).unwrap();
        // A file's production code ends at its inline test module.
        let mut lines = source.lines().enumerate().peekable();
        while let Some((at, line)) = lines.next() {
            let trimmed = line.trim();
            let next = lines.peek().map_or("", |(_, next)| next.trim());
            if trimmed == "#[cfg(test)]" && next.starts_with("mod ") && next.ends_with('{') {
                break;
            }
            if !trimmed.starts_with("//") && names_an_icon(line) {
                offenders.push(format!("{}:{}: {trimmed}", path.display(), at + 1));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "an icon is named outside icons.rs; add it to Glyph, Chrome or Page there:\n{}",
        offenders.join("\n")
    );
}
