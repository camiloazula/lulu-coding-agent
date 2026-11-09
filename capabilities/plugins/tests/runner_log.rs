//! A failed hook is logged once at warn, naming the plugin, the hook and the
//! reason; a hook that answers is not logged at warn at all.
//!
//! Its own test binary with one test: the capture is the process's global
//! subscriber, so no other test's events can land in it, and no callsite can
//! cache an interest from a thread that had no subscriber.
#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "tests: a failed step should fail the test loudly"
)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use capabilities_core::plugin_wire::HookPoint;
use capability_plugins::hooks::{HookMode, HookSpec};
use capability_plugins::{run_hook, AsyncProcesses, AsyncStart, HookOutcome, RunContext};
use serde_json::{json, Value};
use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::Layer;

const HOOK: &str = env!("CARGO_BIN_EXE_test_hook");

type Fields = BTreeMap<String, String>;

/// Every warn event, as its fields.
#[derive(Clone, Default)]
struct Warnings(Arc<Mutex<Vec<Fields>>>);

impl Warnings {
    fn take(&self) -> Vec<Fields> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

struct Collect<'a>(&'a mut Fields);

impl Visit for Collect<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(
            field.name().to_owned(),
            format!("{value:?}").replace('"', ""),
        );
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }
}

impl<S: tracing::Subscriber> Layer<S> for Warnings {
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
        if *event.metadata().level() != tracing::Level::WARN {
            return;
        }
        let mut fields = Fields::new();
        event.record(&mut Collect(&mut fields));
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(fields);
    }
}

fn spec(command: &[&str], timeout: Duration) -> HookSpec {
    HookSpec {
        command: command.iter().map(|part| (*part).to_owned()).collect(),
        timeout,
        timeout_given: true,
        matcher: None,
        is_async: false,
        status_message: None,
        mode: HookMode::Command,
        command_outside_root: false,
    }
}

#[tokio::test]
async fn each_failure_is_logged_once_at_warn_and_a_reply_never() {
    let warnings = Warnings::default();
    tracing::subscriber::set_global_default(tracing_subscriber::registry().with(warnings.clone()))
        .expect("the only subscriber of this binary");

    let tmp = tempfile::TempDir::new().unwrap();
    let dir = tmp.path().join("probe");
    std::fs::create_dir_all(&dir).unwrap();
    let ctx = RunContext {
        plugin: "probe".to_owned(),
        dir,
        data_dir: tmp.path().join("data"),
        session: "s-1".to_owned(),
        secret_env: Vec::new(),
        sandbox: None,
    };
    let input = json!({"protocol": 1, "draft": "Done."});

    // A reply: nothing at warn, though the program writes to stderr.
    let ok = spec(&[HOOK, "stderr"], Duration::from_secs(10));
    let outcome: HookOutcome<Value> =
        run_hook(&ctx, HookPoint::BeforeFinish, &ok, input.clone()).await;
    assert!(outcome.reply().is_some());
    assert!(warnings.take().is_empty());

    let mut outside = spec(&["./../x"], Duration::from_secs(1));
    outside.command_outside_root = true;
    let failures = [
        (
            spec(&[HOOK, "exit3"], Duration::from_secs(10)),
            "exited with 3",
        ),
        (
            spec(&[HOOK, "garbage"], Duration::from_secs(10)),
            "not valid",
        ),
        (
            spec(&[HOOK, "sleep"], Duration::from_millis(200)),
            "timed out",
        ),
        (
            spec(&["no-such-program-lulu-test"], Duration::from_secs(1)),
            "could not start",
        ),
        (outside, "could not start"),
        (
            spec(&[HOOK, "rpc_error"], Duration::from_secs(10)),
            "the gate crashed",
        ),
    ];
    for (hook, says) in failures {
        let outcome: HookOutcome<Value> =
            run_hook(&ctx, HookPoint::BeforeFinish, &hook, input.clone()).await;
        assert!(outcome.failure().is_some(), "{says}");
        let logged = warnings.take();
        assert_eq!(logged.len(), 1, "{says}: {logged:?}");
        let fields = &logged[0];
        assert_eq!(fields["plugin"], "probe", "{says}");
        assert_eq!(fields["hook"], "before_finish", "{says}");
        assert!(fields["message"].contains(says), "{says}: {fields:?}");
        // The request's text never reaches the log.
        assert!(!fields["message"].contains("Done."), "{says}");
    }

    // An async hook that cannot start: once.
    let set = AsyncProcesses::new();
    let missing = spec(&["no-such-program-lulu-test"], Duration::from_secs(1));
    let started = set.start(&ctx, HookPoint::AfterTurn, &missing, input.clone());
    assert!(matches!(started, AsyncStart::Failed(_)));
    let logged = warnings.take();
    assert_eq!(logged.len(), 1, "{logged:?}");
    assert_eq!(logged[0]["hook"], "after_turn");
}
