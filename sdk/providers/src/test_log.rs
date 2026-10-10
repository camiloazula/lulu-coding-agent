//! A test-only `tracing` layer that keeps every event and every span's fields,
//! so a test can assert what reached the log and what a span recorded.
//!
//! One subscriber is installed for the whole test process, once, and routes
//! each event to the capture its own thread installed. A per-test
//! `set_default` subscriber is not enough: `tracing` caches one `Interest` per
//! callsite, and when a single dispatcher is live it computes that interest
//! from the registering thread's default alone. A test thread with no
//! subscriber of its own that reaches a callsite first caches `never` for it,
//! and the test that did install a subscriber then sees none of its events.
//! A process-wide subscriber answers `always` to every thread, so what a
//! capture sees depends only on what its own thread logged.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt::Debug;
use std::sync::{Arc, Mutex, Once, PoisonError};

use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::Layer;

type Fields = BTreeMap<String, String>;

#[derive(Default)]
struct Inner {
    events: Vec<(Level, Fields)>,
    spans: BTreeMap<u64, (String, Fields)>,
}

/// What a test run logged. Install it with [`Captured::install`] and keep the
/// guard alive for the whole test. It sees what the installing thread logs (a
/// current-thread `tokio::test` runs every task on the test's own thread) and
/// nothing a parallel test logs on its own.
#[derive(Clone, Default)]
pub(crate) struct Captured(Arc<Mutex<Inner>>);

thread_local! {
    /// The capture the current thread's test installed, if it did.
    static CURRENT: RefCell<Option<Captured>> = const { RefCell::new(None) };
}

static GLOBAL: Once = Once::new();

/// Ends a capture when dropped, handing the thread back what it had before.
pub(crate) struct CaptureGuard {
    previous: Option<Captured>,
}

impl Drop for CaptureGuard {
    fn drop(&mut self) {
        let previous = self.previous.take();
        CURRENT.with(|current| *current.borrow_mut() = previous);
    }
}

/// The routing layer: it holds nothing and hands each callback to the
/// capture installed on the calling thread.
struct Router;

struct Collect<'a>(&'a mut Fields);

impl Visit for Collect<'_> {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_string(), value.to_string());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.0
            .insert(field.name().to_string(), format!("{value:?}"));
    }
}

impl Captured {
    pub(crate) fn install() -> (Self, CaptureGuard) {
        GLOBAL.call_once(|| {
            tracing::subscriber::set_global_default(tracing_subscriber::registry().with(Router))
                .expect("no other test installs a global tracing subscriber");
        });
        let captured = Self::default();
        let previous = CURRENT.with(|current| current.borrow_mut().replace(captured.clone()));
        (captured, CaptureGuard { previous })
    }

    /// The capture installed on this thread.
    fn current() -> Option<Self> {
        CURRENT.with(|current| current.borrow().clone())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Every warning's fields, `message` included.
    pub(crate) fn warnings(&self) -> Vec<Fields> {
        self.lock()
            .events
            .iter()
            .filter(|(level, _)| *level == Level::WARN)
            .map(|(_, fields)| fields.clone())
            .collect()
    }

    /// Every `info` event's fields, `message` included.
    pub(crate) fn infos(&self) -> Vec<Fields> {
        self.lock()
            .events
            .iter()
            .filter(|(level, _)| *level == Level::INFO)
            .map(|(_, fields)| fields.clone())
            .collect()
    }

    /// The running count on the last skip warning for `kind`, if any.
    pub(crate) fn skip_count(&self, kind: &str) -> Option<String> {
        self.warnings()
            .iter()
            .filter(|fields| fields.get("kind").map(String::as_str) == Some(kind))
            .filter_map(|fields| fields.get("count").cloned())
            .next_back()
    }

    /// The fields of every span named `name`, in creation order.
    pub(crate) fn spans(&self, name: &str) -> Vec<Fields> {
        self.lock()
            .spans
            .values()
            .filter(|(span_name, _)| span_name == name)
            .map(|(_, fields)| fields.clone())
            .collect()
    }
}

impl<S: Subscriber> Layer<S> for Router {
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, _ctx: Context<'_, S>) {
        let Some(captured) = Captured::current() else {
            return;
        };
        let mut fields = Fields::new();
        attrs.record(&mut Collect(&mut fields));
        captured
            .lock()
            .spans
            .insert(id.into_u64(), (attrs.metadata().name().to_string(), fields));
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, _ctx: Context<'_, S>) {
        let Some(captured) = Captured::current() else {
            return;
        };
        let mut inner = captured.lock();
        if let Some((_, fields)) = inner.spans.get_mut(&id.into_u64()) {
            values.record(&mut Collect(fields));
        }
    }

    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let Some(captured) = Captured::current() else {
            return;
        };
        let mut fields = Fields::new();
        event.record(&mut Collect(&mut fields));
        captured
            .lock()
            .events
            .push((*event.metadata().level(), fields));
    }
}
