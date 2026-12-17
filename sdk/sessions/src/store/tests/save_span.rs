//! The span a save opens: its name and fields, in order, as logs read them.

use std::sync::{Arc, Mutex};

use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

use super::*;

/// A span opened: its name, and its fields as `name=value` (`name=?value`
/// for one recorded by `Debug` or `Display`).
type Opened = (String, Vec<String>);

/// Every span opened while it is the default.
#[derive(Clone, Default)]
struct Spans(Arc<Mutex<Vec<Opened>>>);

struct Fields(Vec<String>);

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.push(format!("{}={value}", field.name()));
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.0.push(format!("{}={value}", field.name()));
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.push(format!("{}=?{value:?}", field.name()));
    }
}

impl Subscriber for Spans {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, span: &Attributes<'_>) -> Id {
        let mut fields = Fields(Vec::new());
        span.record(&mut fields);
        let mut spans = self.0.lock().unwrap();
        spans.push((span.metadata().name().to_string(), fields.0));
        Id::from_u64(spans.len() as u64)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, _: &Event<'_>) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

#[tokio::test]
async fn a_save_opens_its_span_with_the_fields_it_always_had() {
    let (_sessions, store) = saved_store(&[]).await;
    let lock = store.lock("one").await.unwrap().unwrap();
    let spans = Spans::default();
    let _default = tracing::subscriber::set_default(spans.clone());
    store
        .save(
            &lock,
            ToSave {
                messages: &[Message::user("hi"), Message::assistant_text("hello")],
                model_name: "m",
                cwd: "/w",
                session_id: "one",
                tip: None,
            },
        )
        .await
        .unwrap();
    let spans = spans.0.lock().unwrap();
    let save = spans.iter().find(|(name, _)| name == "save").unwrap();
    assert_eq!(
        save.1,
        [
            "model_name=m",
            "cwd=/w",
            "session_id=one",
            "session.model=?m",
            "session.message_count=2",
        ]
    );
}
