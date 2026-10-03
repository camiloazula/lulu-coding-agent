//! A test-only `tracing` layer that keeps every event and every span's fields,
//! so a test can assert what reached the log and what a span recorded.

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::sync::{Arc, Mutex, PoisonError};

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
/// guard alive for the whole test (a current-thread `tokio::test` runs every
/// task on the test's own thread, so the thread-local default sees them all).
#[derive(Clone, Default)]
pub(crate) struct Captured(Arc<Mutex<Inner>>);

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
    pub(crate) fn install() -> (Self, tracing::subscriber::DefaultGuard) {
        let captured = Self::default();
        let subscriber = tracing_subscriber::registry().with(captured.clone());
        let guard = tracing::subscriber::set_default(subscriber);
        (captured, guard)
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

impl<S: Subscriber> Layer<S> for Captured {
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, _ctx: Context<'_, S>) {
        let mut fields = Fields::new();
        attrs.record(&mut Collect(&mut fields));
        self.lock()
            .spans
            .insert(id.into_u64(), (attrs.metadata().name().to_string(), fields));
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, _ctx: Context<'_, S>) {
        if let Some((_, fields)) = self.lock().spans.get_mut(&id.into_u64()) {
            values.record(&mut Collect(fields));
        }
    }

    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let mut fields = Fields::new();
        event.record(&mut Collect(&mut fields));
        self.lock().events.push((*event.metadata().level(), fields));
    }
}
