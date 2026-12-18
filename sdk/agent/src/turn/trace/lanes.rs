//! A turn as four lanes of time (`docs/design/app.md` §16,
//! "Zoom in three steps"): what a frontend draws of a turn from far away,
//! every node a bar against the turn's own clock in the lane of what it was
//! (your message, the model, the tools, waiting on you). It is read from the
//! turn's nodes, so it says what they say and nothing more.

use super::{NodeId, NodeKind, NodeStatus, TraceNode, TraceTurn};

/// One of a turn's four lanes, top to bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Track {
    /// Your message: a mark where the turn began.
    You,
    /// Each request, from its start to its end.
    Model,
    /// Each call, from when it ran (after any wait) to its end.
    Tools,
    /// Each time the turn stood waiting on your answer.
    Waiting,
}

impl Track {
    /// The four, in the order they are drawn.
    pub const ALL: [Self; 4] = [Self::You, Self::Model, Self::Tools, Self::Waiting];

    /// The lane's name, as its label says it.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::You => "You",
            Self::Model => "Model",
            Self::Tools => "Tools",
            Self::Waiting => "Waiting",
        }
    }
}

/// What a bar is, which its colour says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarTone {
    /// Your message.
    Mark,
    /// A request before it wrote: it thought, or had not begun to answer.
    Thinking,
    /// A request writing: its text, or the calls of its reply.
    Writing,
    /// A call that ran and ended well.
    Call,
    /// A call that still runs.
    Running,
    /// A call that failed, or that you denied.
    Failed,
    /// A call the run itself refused to run (a guard): not a failure.
    Held,
    /// A call the turn stopped before it ended.
    Stopped,
    /// The turn waiting on you.
    Wait,
    /// Lulu speaking to the model on its own (a nudge): a mark.
    Nudge,
    /// The machinery: a change to the session, a request shed to fit. A
    /// mark.
    Machinery,
}

/// One bar of a lane: a node's time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bar {
    pub track: Track,
    /// The node it is the time of: a request has two bars, its thinking and
    /// its writing, both its own.
    pub node: NodeId,
    /// When it began, from the turn's start.
    pub began_ms: u64,
    /// How long it took, or has taken so far.
    pub took_ms: u64,
    pub tone: BarTone,
}

impl Bar {
    #[must_use]
    pub const fn ended_ms(&self) -> u64 {
        self.began_ms.saturating_add(self.took_ms)
    }
}

/// A turn's lanes: its bars, and the clock they are drawn against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lanes {
    /// The turn's clock: how long it ran, or has run so far. Zero for a
    /// saved turn, whose times are not kept.
    pub span_ms: u64,
    /// The bars, lane by lane ([`Track::ALL`]'s order), each lane's from the
    /// first to begin.
    pub bars: Vec<Bar>,
    /// The turn was replayed from a saved session: it has no clock, and its
    /// answer takes the whole lane.
    pub saved: bool,
}

impl Lanes {
    /// Where `bar` lies along its lane, from its start to its end as shares
    /// of the turn's clock (0 to 1). A saved turn has no clock: its answer
    /// takes the whole lane and its mark stands at the start. A turn whose
    /// clock has not moved yet has everything at its start.
    #[must_use]
    pub fn share(&self, bar: &Bar) -> (f32, f32) {
        if self.saved {
            return match bar.track {
                Track::Model => (0., 1.),
                _ => (0., 0.),
            };
        }
        if self.span_ms == 0 {
            return (0., 0.);
        }
        let at = |ms: u64| (ms as f64 / self.span_ms as f64).clamp(0., 1.) as f32;
        (at(bar.began_ms), at(bar.ended_ms()))
    }
}

impl TraceTurn {
    /// The turn as four lanes of time: your message a mark; each request a
    /// bar in two tones, thinking until the first of its text (or, when it
    /// wrote none, until its last thought ended), then writing; each call
    /// that ran a bar from when it ran, in the tone of how it ended; each
    /// wait on you a bar. A saved turn is the mark and one bar, its answer.
    #[must_use]
    pub fn lanes(&self) -> Lanes {
        let mut bars = Vec::new();
        let end_row = self.end_row();
        for node in &self.nodes {
            // What happened after the turn ended is not of its time.
            if super::trace_turn::is_after(end_row, node) {
                continue;
            }
            match &node.kind {
                NodeKind::You => bars.push(bar(Track::You, node, 0, 0, BarTone::Mark)),
                NodeKind::Text { .. } if self.saved => {
                    bars.push(bar(Track::Model, node, 0, 0, BarTone::Writing));
                }
                NodeKind::Request(_) => self.model_bars(node, &mut bars),
                NodeKind::Tool(_) => {
                    let tone = match node.status {
                        // Not run yet: its wait is the time it has.
                        NodeStatus::Waiting => continue,
                        NodeStatus::Running => BarTone::Running,
                        NodeStatus::Done => BarTone::Call,
                        NodeStatus::Failed | NodeStatus::Denied => BarTone::Failed,
                        NodeStatus::Held => BarTone::Held,
                        NodeStatus::Stopped => BarTone::Stopped,
                    };
                    bars.push(bar(
                        Track::Tools,
                        node,
                        node.began_ms,
                        node.elapsed_ms,
                        tone,
                    ));
                }
                NodeKind::Waiting { .. } => bars.push(bar(
                    Track::Waiting,
                    node,
                    node.began_ms,
                    node.elapsed_ms,
                    BarTone::Wait,
                )),
                // Lulu's own message, between two of the model's requests.
                NodeKind::Nudge(_) => {
                    bars.push(bar(Track::Model, node, node.began_ms, 0, BarTone::Nudge));
                }
                // A change to the session is yours, or the agent's: a mark
                // on your lane; what a request was shed of, on the model's.
                NodeKind::Setting(_) => {
                    bars.push(bar(Track::You, node, node.began_ms, 0, BarTone::Machinery));
                }
                NodeKind::Context(super::ContextAside::Shed(_)) => {
                    bars.push(bar(
                        Track::Model,
                        node,
                        node.began_ms,
                        0,
                        BarTone::Machinery,
                    ));
                }
                _ => {}
            }
        }
        bars.sort_by_key(|bar| (bar.track, bar.began_ms));
        let span_ms = if self.saved {
            0
        } else {
            bars.iter()
                .map(Bar::ended_ms)
                .fold(self.elapsed_ms, u64::max)
        };
        Lanes {
            span_ms,
            bars,
            saved: self.saved,
        }
    }

    /// The bars of `request`: thinking, then writing, split where it began
    /// to write.
    fn model_bars(&self, request: &TraceNode, bars: &mut Vec<Bar>) {
        let (began, ended) = (
            request.began_ms,
            request.began_ms.saturating_add(request.elapsed_ms),
        );
        // What it streamed: what rides in its card (its text, its thoughts),
        // and its drafts with cards of their own, known by its number within
        // its time (a run resumed in the same turn numbers its requests from
        // 1 again).
        let inside = || {
            self.nodes.iter().filter(move |node| {
                node.inside == Some(request.id)
                    || (node.inside.is_none()
                        && matches!(node.kind, NodeKind::Draft { .. })
                        && node.request == request.request
                        && (began..=ended).contains(&node.began_ms))
            })
        };
        let wrote = inside()
            .filter(|node| matches!(node.kind, NodeKind::Text { .. } | NodeKind::Draft { .. }))
            .map(|node| node.began_ms)
            .min();
        let thought = inside()
            .filter(|node| matches!(node.kind, NodeKind::Thinking))
            .map(|node| node.began_ms.saturating_add(node.elapsed_ms))
            .max();
        let split = wrote.or(thought).map_or(began, |at| at.clamp(began, ended));
        if split > began {
            bars.push(bar(
                Track::Model,
                request,
                began,
                split - began,
                BarTone::Thinking,
            ));
        }
        if split < ended || split == began {
            bars.push(bar(
                Track::Model,
                request,
                split,
                ended - split,
                BarTone::Writing,
            ));
        }
    }
}

const fn bar(track: Track, node: &TraceNode, began_ms: u64, took_ms: u64, tone: BarTone) -> Bar {
    Bar {
        track,
        node: node.id,
        began_ms,
        took_ms,
        tone,
    }
}
