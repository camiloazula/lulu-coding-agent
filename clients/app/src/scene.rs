//! The critter's scenes on the running line (`app.md` §4, §5): the mark,
//! 44 px wide, doing a little something for each phase of a turn. Reading is
//! a book, thinking a scratch of the head and a bulb, writing a pencil on a
//! pad, calling a rummage in a toolbox that comes up with the tool for the
//! verb, running a hammer, compacting a box pressed flat, a hook a fishing
//! rod, and working a jog on the spot.
//!
//! This is the motion itself, and pure: which scene a phase is, how long its
//! loop is, and where every layer of it is `t` ms into the phase, as moves of
//! shapes. Each scene is a pure function of its loop position (0 to 1) from
//! eased keyframes, so the same time is the same picture whatever was drawn
//! before it. `views::live_mark` paints it and asks for the frames.
//!
//! The geometry is in the stage's units: the mark's own box is 560 by 440
//! (from `-10, -10`), and the stage is 680 by 520 round it, so the critter
//! never shifts when the phase changes and its props have room to reach out.
//! Every layer is one colour ([`LayerPaint`]) given a scale, a turn and a move
//! about its pivot, and an opacity: nothing else changes, no shape morphs.

mod motion;
mod rig;
mod scenes;
mod shape;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use agent::capabilities_core::RecoverPoisonedLock;
use agent::turn::Phase;

pub use motion::Affine;
pub use rig::{LayerPaint, RigLayer};
pub use shape::{Poly, Seg, Shape};

/// The stage every scene is drawn on: its left, top, width and height.
pub const STAGE: [f32; 4] = [-70., -80., 680., 520.];

/// How wide the critter is on the line, in px: the mark's box (560 units).
pub const MARK_WIDTH: f32 = 44.;

/// How many units the mark's box is wide.
pub const MARK_UNITS: f32 = 560.;

/// Where the critter's middle is, down the stage, in px at [`MARK_WIDTH`]:
/// the word and the time are centred on it, not on the stage.
#[must_use]
pub fn middle() -> f32 {
    (-10. + 440. / 2. - STAGE[1]) * px_per_unit()
}

/// How many px a unit of the stage is.
#[must_use]
pub fn px_per_unit() -> f32 {
    MARK_WIDTH / MARK_UNITS
}

/// The stage's width and height in px.
#[must_use]
pub fn stage_px() -> (f32, f32) {
    (STAGE[2] * px_per_unit(), STAGE[3] * px_per_unit())
}

/// The tool Calling lifts out of the toolbox, one for each kind of verb.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Prop {
    /// A magnifier.
    Search,
    /// A pencil.
    Edit,
    /// A page.
    Read,
    /// A wrench.
    Run,
    /// A globe.
    Fetch,
}

impl Prop {
    /// The tool for the verb a call declares (`ToolDisplay::verb`, the
    /// `Phase::Calling` verb): lulu's own tools say `Read`, `Create`, `Edit`,
    /// `Run`, `Search`, `Map`, `Detect`, `Fetch` and `Use`; the memory,
    /// vision, tool-search and MCP tools `Recall`, `Describe`, `Load`,
    /// `List`, `Call` and `Get`. A verb that is none of these, and a call
    /// that declares none, takes the wrench: a tool is a tool.
    #[must_use]
    pub fn for_verb(verb: Option<&str>) -> Self {
        verb.and_then(Self::known).unwrap_or(Self::Run)
    }

    /// The tool for `verb`, when one of lulu's tools says it.
    #[must_use]
    pub fn known(verb: &str) -> Option<Self> {
        Some(match verb {
            "Read" | "Use" => Self::Read,
            "Create" | "Edit" => Self::Edit,
            "Run" | "Load" | "Call" | "Wait" | "Stop" => Self::Run,
            "Search" | "Map" | "Detect" | "Describe" | "Recall" | "List" => Self::Search,
            "Fetch" | "Get" => Self::Fetch,
            _ => return None,
        })
    }

    /// The layer's name in the rig. It keeps the `tool:` the scene's layers
    /// were named with before the type was `Prop`: a test reads the names.
    const fn name(self) -> &'static str {
        match self {
            Self::Search => "tool:Search",
            Self::Edit => "tool:Edit",
            Self::Read => "tool:Read",
            Self::Run => "tool:Run",
            Self::Fetch => "tool:Fetch",
        }
    }
}

/// What the critter is doing: one scene for each phase of a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scene {
    Reading,
    Thinking,
    Writing,
    /// Rummaging for the tool a call is about.
    Calling(Prop),
    Running,
    Compacting,
    Hook,
    Working,
}

impl Scene {
    /// The scene of a turn's phase.
    #[must_use]
    pub fn of(phase: &Phase) -> Self {
        match phase {
            Phase::Reading => Self::Reading,
            Phase::Thinking => Self::Thinking,
            Phase::Writing => Self::Writing,
            Phase::Calling { verb, .. } => Self::Calling(Prop::for_verb(verb.as_deref())),
            // The stream is quiet and a call may be being written whole: no
            // tool is known, and a tool is a tool (`Prop::for_verb`).
            Phase::Quiet { .. } => Self::Calling(Prop::Run),
            Phase::Running => Self::Running,
            Phase::Compacting => Self::Compacting,
            Phase::Hook { .. } => Self::Hook,
            Phase::Working => Self::Working,
        }
    }

    /// How long one loop of the scene is, in ms.
    #[must_use]
    pub const fn loop_ms(self) -> u64 {
        match self {
            Self::Reading | Self::Thinking => 3_200,
            Self::Writing | Self::Calling(_) | Self::Hook => 3_000,
            Self::Running | Self::Working => 2_000,
            Self::Compacting => 2_800,
        }
    }

    /// The position in the loop (0 to 1) that is the scene's one still frame,
    /// drawn where nothing moves: a held clock, less motion asked for, a
    /// window behind another.
    #[must_use]
    pub const fn rest(self) -> f32 {
        match self {
            Self::Reading => 0.12,
            Self::Thinking => 0.72,
            Self::Writing => 0.42,
            Self::Calling(_) => 0.75,
            Self::Running => 0.27,
            Self::Compacting => 0.6,
            Self::Hook => 0.3,
            Self::Working => 0.125,
        }
    }

    /// Where in its loop the scene is `ms` after its phase began.
    #[must_use]
    pub fn position(self, ms: u64) -> f32 {
        let length = self.loop_ms();
        (ms % length) as f32 / length as f32
    }
}

/// The scene drawn: every layer, back to front.
#[derive(Debug, Clone, PartialEq)]
pub struct Pose {
    pub scene: Scene,
    /// Where in the loop it is, 0 to 1.
    pub at: f32,
    pub layers: Vec<RigLayer>,
}

/// `scene` at `ms` after its phase began: `None` is its still frame.
#[must_use]
pub fn pose(scene: Scene, ms: Option<u64>) -> Pose {
    let at = ms.map_or(scene.rest(), |ms| scene.position(ms));
    at_position(scene, at)
}

/// `scene` at the position `at` in its loop.
#[must_use]
pub fn at_position(scene: Scene, at: f32) -> Pose {
    Pose {
        scene,
        at,
        layers: scenes::draw(scene, at),
    }
}

/// The polygons that fill a layer's shapes, in the shapes' own units. A
/// layer's shapes are fixed (the pose only moves them), so they are worked out
/// the first time a layer is asked for and shared after that: a frame applies
/// each layer's move to them and builds nothing.
#[must_use]
pub fn polygons(layer: &RigLayer) -> Arc<[Poly]> {
    /// A layer's shapes (where they are, how many) and their polygons.
    type Worked = Mutex<HashMap<(usize, usize), Arc<[Poly]>>>;
    static WORKED: OnceLock<Worked> = OnceLock::new();
    let key = (layer.shapes.as_ptr() as usize, layer.shapes.len());
    WORKED
        .get_or_init(Mutex::default)
        .lock()
        .recover_poisoned()
        .entry(key)
        .or_insert_with(|| layer.shapes.iter().flat_map(Shape::polygons).collect())
        .clone()
}

#[cfg(test)]
mod tests;
