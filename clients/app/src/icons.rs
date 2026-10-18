//! The icon set (`docs/design/app.md` §5): the TUI's glyphs as 14 px stroke
//! icons (Lucide shapes from gpui-kit's assets), each painted in the token of
//! the row it sits in, so colour still comes with a shape.
//!
//! This is the one place an icon is named: every view asks for a [`Glyph`]
//! (a meaning the TUI draws as a character) or a [`Chrome`] icon (what an
//! icon-only button does), and a test fails when another module names one.
//! The ring that turns, the meter's bar and the send/stop button are here
//! too, since they are drawn from the same rules.

use capability_permission::Mode;
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{
    div, percentage, px, AnyElement, IntoElement as _, ParentElement as _, Styled as _,
    Transformation,
};

use crate::theme::{Colour, Tokens};

/// An icon is 14 px wide and high (gpui-component's small size).
pub const SIZE: f32 = 14.;

/// What a status icon means: one meaning each, the TUI's (`tui.md` §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    /// `✓` done.
    Done,
    /// `✗` failed.
    Failed,
    /// `⊘` waiting on you.
    Waiting,
    /// `⊘` stopped by you.
    StoppedByYou,
    /// `▲` stopped early.
    StoppedEarly,
    /// `◇` reasoning.
    Reasoning,
    /// `↻` a draft rejected and retried.
    Retried,
    /// `→` a notice.
    Notice,
    /// `⠋` and `⊙`, drawn still: the ring of a session or a step that runs
    /// where nothing turns it (see [`ring`] for the one that turns).
    Running,
    /// `↳` a queued message.
    Queued,
    /// `▸` folded.
    Folded,
    /// `▾` unfolded.
    Unfolded,
    /// `●` `◆` `▲` the permission mode.
    Mode(Mode),
}

impl Glyph {
    /// `▾` when `open`, else `▸`.
    #[must_use]
    pub fn fold(open: bool) -> Self {
        if open {
            Self::Unfolded
        } else {
            Self::Folded
        }
    }

    /// The shape and the token this meaning is painted in (§5's table).
    #[must_use]
    pub fn look(self, t: &Tokens) -> (IconName, Colour) {
        match self {
            Self::Done => (IconName::CircleCheck, t.ok),
            Self::Failed => (IconName::CircleX, t.err),
            Self::Waiting => (IconName::CircleQuestionMark, t.warn),
            Self::StoppedByYou => (IconName::CirclePause, t.hint),
            Self::StoppedEarly => (IconName::TriangleAlert, t.warn),
            Self::Reasoning => (IconName::Sparkles, t.hint),
            Self::Retried => (IconName::RotateCcw, t.muted),
            Self::Notice => (IconName::Info, t.muted),
            Self::Running => (IconName::LoaderCircle, t.accent),
            Self::Queued => (IconName::CornerDownRight, t.hint),
            Self::Folded => (IconName::ChevronRight, t.hint),
            Self::Unfolded => (IconName::ChevronDown, t.hint),
            Self::Mode(Mode::Default) => (IconName::ShieldCheck, t.mode_default),
            Self::Mode(Mode::Auto) => (IconName::Zap, t.mode_auto),
            Self::Mode(Mode::Bypass) => (IconName::ShieldOff, t.mode_bypass),
        }
    }

    /// The token this meaning is painted in: what a line of words beside it
    /// takes too.
    #[must_use]
    pub fn paint(self, t: &Tokens) -> Colour {
        self.look(t).1
    }

    /// The icon, 14 px, painted in its token.
    #[must_use]
    pub fn icon(self, t: &Tokens) -> Icon {
        let (name, paint) = self.look(t);
        Icon::new(name).small().text_color(paint)
    }

    /// [`Self::icon`] as an element.
    #[must_use]
    pub fn element(self, t: &Tokens) -> AnyElement {
        self.icon(t).into_any_element()
    }
}

/// The icon of a button or a control that does something, not a status: the
/// caller paints it (a button's colour changes under the pointer).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chrome {
    /// Search a list.
    Search,
    /// A new session.
    NewSession,
    /// The sidebar's toggle.
    Sidebar,
    /// Close the pane.
    ClosePane,
    /// Remove an attachment.
    Remove,
    /// Edit a queued message.
    Edit,
    /// Remove a queued message.
    Dismiss,
    /// Open a path in the editor.
    OpenInEditor,
    /// Copy a path.
    Copy,
    /// A pasted text's thumbnail.
    File,
    /// Pick up a session.
    Resume,
    /// A starter.
    Begin,
    /// The send button's arrow.
    Send,
    /// The stop button's square.
    Stop,
}

impl Chrome {
    fn name(self) -> IconName {
        match self {
            Self::Search => IconName::Search,
            Self::NewSession => IconName::Plus,
            Self::Sidebar => IconName::PanelLeft,
            Self::ClosePane | Self::Dismiss => IconName::X,
            Self::Remove => IconName::Close,
            Self::Edit => IconName::Pencil,
            Self::OpenInEditor => IconName::ExternalLink,
            Self::Copy => IconName::Copy,
            Self::File => IconName::File,
            Self::Resume => IconName::RotateCcw,
            Self::Begin => IconName::ChevronRight,
            Self::Send => IconName::ArrowUp,
            Self::Stop => IconName::Square,
        }
    }

    /// The icon, 14 px, in the colour of the text around it.
    #[must_use]
    pub fn icon(self) -> Icon {
        Icon::new(self.name()).small()
    }

    /// The icon, 14 px, painted in `paint`.
    #[must_use]
    pub fn painted(self, paint: Colour) -> Icon {
        self.icon().text_color(paint)
    }
}

/// The tick in a checked box: 10 px, in the box's own contrast (a box is
/// 16 px, so the tick is smaller than an icon).
#[must_use]
pub fn tick(paint: Colour) -> Icon {
    Icon::new(IconName::Check).size(px(10.)).text_color(paint)
}

/// Ticks in one turn of the ring.
const RING_TICKS: u32 = 8;

/// The ring (§5, `⠋` and `⊙`): one turn in eight ticks of the window's clock
/// (`Workspace::tick`, 80 ms like the TUI's), still when the clock is held.
/// It turns with that tick, not with a frame callback of its own: that would
/// draw the whole window at the display's rate for as long as the turn runs.
#[must_use]
pub fn ring(t: &Tokens, tick: u32) -> AnyElement {
    Glyph::Running
        .icon(t)
        .transform(Transformation::rotate(percentage(
            (tick % RING_TICKS) as f32 / RING_TICKS as f32,
        )))
        .into_any_element()
}

/// The meter's bar (§5, `▰`): 56 × 6 px.
pub const METER: (f32, f32) = (56., 6.);

/// The token the meter fills with: `accent`, `warn` past the proactive mark.
#[must_use]
pub fn meter_fill(t: &Tokens, near_full: bool) -> Colour {
    if near_full {
        t.warn
    } else {
        t.accent
    }
}

/// The meter's bar: `fraction` of it filled, on `line`.
#[must_use]
pub fn meter(t: &Tokens, fraction: f32, near_full: bool) -> AnyElement {
    div()
        .w(px(METER.0))
        .h(px(METER.1))
        .rounded(px(3.))
        .bg(t.line)
        .child(
            div()
                .h_full()
                .rounded(px(3.))
                .w(px(METER.0 * fraction))
                .bg(meter_fill(t, near_full)),
        )
        .into_any_element()
}

/// The send button's icon, its fill and its label (§5): a round `accent`
/// button with an up arrow; a square Stop while a turn runs; grey under a
/// question.
#[must_use]
pub fn send_look(t: &Tokens, running: bool, waiting: bool) -> (Chrome, Colour, &'static str) {
    match (running, waiting) {
        (true, true) => (Chrome::Stop, t.hint, "Stop"),
        (true, false) => (Chrome::Stop, t.accent, "Stop"),
        (false, _) => (Chrome::Send, t.accent, "Send"),
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    fn same(a: Colour, b: Colour) -> bool {
        a == b
    }

    /// `app.md` §5's table: the shape and the token of each meaning.
    #[test]
    fn each_glyph_is_the_icon_and_token_section_5_names() {
        let t = Tokens::dark();
        for (glyph, name, paint) in [
            (Glyph::Done, IconName::CircleCheck, t.ok),
            (Glyph::Failed, IconName::CircleX, t.err),
            (Glyph::Waiting, IconName::CircleQuestionMark, t.warn),
            (Glyph::StoppedByYou, IconName::CirclePause, t.hint),
            (Glyph::StoppedEarly, IconName::TriangleAlert, t.warn),
            (Glyph::Reasoning, IconName::Sparkles, t.hint),
            (Glyph::Retried, IconName::RotateCcw, t.muted),
            (Glyph::Notice, IconName::Info, t.muted),
            (Glyph::Running, IconName::LoaderCircle, t.accent),
            (Glyph::Queued, IconName::CornerDownRight, t.hint),
            (Glyph::Folded, IconName::ChevronRight, t.hint),
            (Glyph::Unfolded, IconName::ChevronDown, t.hint),
            (
                Glyph::Mode(Mode::Default),
                IconName::ShieldCheck,
                t.mode_default,
            ),
            (Glyph::Mode(Mode::Auto), IconName::Zap, t.mode_auto),
            (
                Glyph::Mode(Mode::Bypass),
                IconName::ShieldOff,
                t.mode_bypass,
            ),
        ] {
            let (shape, token) = glyph.look(&t);
            assert_eq!(shape.path(), name.path(), "{glyph:?}");
            assert!(same(token, paint), "{glyph:?} is painted in its token");
        }
    }

    /// The same meaning is the same token in both themes: a glyph never
    /// takes a colour of its own, only the role's.
    #[test]
    fn a_glyph_has_the_same_role_in_dark_and_light() {
        let (dark, light) = (Tokens::dark(), Tokens::light());
        let role = |paint: Colour, t: &Tokens| -> &'static str {
            [
                ("ok", t.ok),
                ("err", t.err),
                ("warn", t.warn),
                ("hint", t.hint),
                ("muted", t.muted),
                ("accent", t.accent),
                ("mode_default", t.mode_default),
                ("mode_auto", t.mode_auto),
                ("mode_bypass", t.mode_bypass),
            ]
            .into_iter()
            .find(|(_, token)| same(*token, paint))
            .map_or("none", |(name, _)| name)
        };
        for glyph in [
            Glyph::Done,
            Glyph::Failed,
            Glyph::Waiting,
            Glyph::StoppedByYou,
            Glyph::StoppedEarly,
            Glyph::Reasoning,
            Glyph::Retried,
            Glyph::Notice,
            Glyph::Running,
            Glyph::Queued,
            Glyph::Folded,
            Glyph::Unfolded,
            Glyph::Mode(Mode::Default),
            Glyph::Mode(Mode::Auto),
            Glyph::Mode(Mode::Bypass),
        ] {
            let (shape_dark, paint_dark) = glyph.look(&dark);
            let (shape_light, paint_light) = glyph.look(&light);
            assert_eq!(shape_dark.path(), shape_light.path(), "{glyph:?}");
            assert_ne!(role(paint_dark, &dark), "none", "{glyph:?} dark");
            assert_eq!(
                role(paint_dark, &dark),
                role(paint_light, &light),
                "{glyph:?}"
            );
        }
    }

    #[test]
    fn the_send_button_is_an_arrow_a_square_or_grey() {
        let t = Tokens::dark();
        let (chrome, fill, label) = send_look(&t, false, false);
        assert_eq!((chrome, label), (Chrome::Send, "Send"));
        assert!(same(fill, t.accent));
        let (chrome, fill, label) = send_look(&t, true, false);
        assert_eq!((chrome, label), (Chrome::Stop, "Stop"));
        assert!(same(fill, t.accent), "Stop is accent while a turn runs");
        let (chrome, fill, _) = send_look(&t, true, true);
        assert_eq!(chrome, Chrome::Stop);
        assert!(same(fill, t.hint), "grey under a question");
        // A question with no turn running (the pane's own run) is still Send.
        assert_eq!(send_look(&t, false, true).0, Chrome::Send);
    }

    #[test]
    fn the_meter_is_accent_and_warn_past_the_mark() {
        let t = Tokens::light();
        assert!(same(meter_fill(&t, false), t.accent));
        assert!(same(meter_fill(&t, true), t.warn));
        assert!((METER.0 - 56.).abs() < f32::EPSILON && (METER.1 - 6.).abs() < f32::EPSILON);
    }

    #[test]
    fn an_icon_is_14_px() {
        assert!((SIZE - 14.).abs() < f32::EPSILON);
    }

    /// The icons the app can draw all resolve in the asset source.
    #[test]
    fn every_icon_resolves_in_the_assets() {
        use gpui_kit::AssetSource as _;
        let t = Tokens::dark();
        let mut names: Vec<IconName> = Vec::new();
        for mode in [Mode::Default, Mode::Auto, Mode::Bypass] {
            names.push(Glyph::Mode(mode).look(&t).0);
        }
        for glyph in [
            Glyph::Done,
            Glyph::Failed,
            Glyph::Waiting,
            Glyph::StoppedByYou,
            Glyph::StoppedEarly,
            Glyph::Reasoning,
            Glyph::Retried,
            Glyph::Notice,
            Glyph::Running,
            Glyph::Queued,
            Glyph::Folded,
            Glyph::Unfolded,
        ] {
            names.push(glyph.look(&t).0);
        }
        for chrome in [
            Chrome::Search,
            Chrome::NewSession,
            Chrome::Sidebar,
            Chrome::ClosePane,
            Chrome::Remove,
            Chrome::Edit,
            Chrome::Dismiss,
            Chrome::OpenInEditor,
            Chrome::Copy,
            Chrome::File,
            Chrome::Resume,
            Chrome::Begin,
            Chrome::Send,
            Chrome::Stop,
        ] {
            names.push(chrome.name());
        }
        for name in names {
            let path = name.path();
            let svg = crate::assets::AppAssets.load(&path).unwrap();
            assert!(svg.is_some_and(|svg| svg.starts_with(b"<svg")), "{path}");
        }
    }

    fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                rust_files(&path, found);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                found.push(path);
            }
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
        for path in files
            .iter()
            .filter(|path| !path.ends_with("src/icons.rs") && !path.ends_with("src/assets.rs"))
        {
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
            "an icon is named outside icons.rs; add it to Glyph or Chrome there:\n{}",
            offenders.join("\n")
        );
    }
}
