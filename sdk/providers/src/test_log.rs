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
use std::marker::PhantomData;
use std::sync::{Arc, Mutex, Once, PoisonError};

use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::Layer;

type Fields = BTreeMap<String, String>;

/// One span the capture saw: the registry's id (it recycles ids of closed
/// spans, so it names a span only while that span is open), its name and fields.
struct SpanRecord {
    id: u64,
    name: String,
    fields: Fields,
}

#[derive(Default)]
struct Inner {
    events: Vec<(Level, Fields)>,
    /// In creation order, one entry per span, even when an id is recycled.
    spans: Vec<SpanRecord>,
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
/// It belongs to the thread that installed it (it is `!Send`), and nested
/// captures on one thread must be dropped in reverse order of installation,
/// which scoped `let` bindings do on their own.
pub(crate) struct CaptureGuard {
    previous: Option<Captured>,
    _same_thread: PhantomData<*const ()>,
}

impl Drop for CaptureGuard {
    fn drop(&mut self) {
        let previous = self.previous.take();
        // The thread-local is already gone only while the thread is exiting,
        // when there is nothing left to restore.
        let _ = CURRENT.try_with(|current| *current.borrow_mut() = previous);
    }
}

/// The routing layer: it holds nothing and hands each callback to the
/// capture installed on the calling thread. That includes `on_record`: a
/// record is kept only by the capture of the thread that makes it, and only
/// for a span that capture saw created, whichever thread created the span.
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
            // `Dispatch::new` rebuilds the interest cache before the global
            // dispatch is stored, so a callsite another thread registers in
            // that window is judged without it and can cache `never`.
            tracing::callsite::rebuild_interest_cache();
        });
        let captured = Self::default();
        let previous = CURRENT.with(|current| current.borrow_mut().replace(captured.clone()));
        (
            captured,
            CaptureGuard {
                previous,
                _same_thread: PhantomData,
            },
        )
    }

    /// The capture installed on this thread. `None` too while the thread's
    /// locals are being destroyed, so a late callback cannot panic.
    fn current() -> Option<Self> {
        CURRENT
            .try_with(|current| current.borrow().clone())
            .ok()
            .flatten()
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

    /// The fields of every span named `name` that was created while this
    /// capture was installed on the creating thread, in creation order.
    pub(crate) fn spans(&self, name: &str) -> Vec<Fields> {
        self.lock()
            .spans
            .iter()
            .filter(|span| span.name == name)
            .map(|span| span.fields.clone())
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
        captured.lock().spans.push(SpanRecord {
            id: id.into_u64(),
            name: attrs.metadata().name().to_string(),
            fields,
        });
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, _ctx: Context<'_, S>) {
        let Some(captured) = Captured::current() else {
            return;
        };
        let mut inner = captured.lock();
        // The newest span with this id: an id is recycled once its span closes.
        if let Some(span) = inner
            .spans
            .iter_mut()
            .rev()
            .find(|span| span.id == id.into_u64())
        {
            values.record(&mut Collect(&mut span.fields));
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Spans come back in creation order, even when the registry hands a
    /// closed span's id to a later one, and a record lands on the newest.
    #[test]
    fn spans_keep_creation_order_across_recycled_ids() {
        let (log, _guard) = Captured::install();
        for n in 0..3 {
            let span = tracing::info_span!("work", n, late = tracing::field::Empty);
            span.record("late", n * 10);
        }
        let seen: Vec<_> = log
            .spans("work")
            .iter()
            .map(|fields| (fields["n"].clone(), fields["late"].clone()))
            .collect();
        let expected: Vec<_> = [("0", "0"), ("1", "10"), ("2", "20")]
            .iter()
            .map(|(n, late)| ((*n).to_string(), (*late).to_string()))
            .collect();
        assert_eq!(seen, expected);
    }

    /// What another thread logs reaches only the capture installed there.
    #[test]
    fn a_capture_sees_only_its_own_thread() {
        let (log, _guard) = Captured::install();
        std::thread::spawn(|| {
            let (other, _guard) = Captured::install();
            tracing::warn!("elsewhere");
            assert_eq!(other.warnings().len(), 1);
        })
        .join()
        .expect("the other thread");
        tracing::warn!("here");
        assert_eq!(log.warnings().len(), 1);
    }
}
